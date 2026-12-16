//! The document store's local backend: the project's `.lf/files/` folder
//! (files=@builtin/local, the files slot's module). A stored
//! document's handle is `lf-files:<key>`, its key the path under
//! `.lf/files/`. Exposing a file (for an external that fetches it across the
//! JSON wire) copies it under `exposed/` and serves it at `/files/<id>`:
//! from `listen-fire serve`'s own listener while it serves, else from a loopback
//! listener of its own that lives as long as the process. The local
//! stand-in for the hosted API's short-lived blob route.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};

#[cfg(feature = "serve")]
use tokio::net::TcpListener;

#[cfg(feature = "serve")]
use crate::http::Response;

use crate::json::{Js, Obj};
use crate::obj;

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
    serving: OnceCell<u16>,
    /// The files slot's module when it is not listen-fire's folder: documents are
    /// put, owned and opened through it (docs/contracts/files-slot.md);
    /// exposing a file for an external still copies it here.
    module: Option<crate::slot_client::SlotClient>,
}

impl Documents {
    pub fn new(lf_dir: &Path) -> Documents {
        Documents { root: lf_dir.join("files"), serving: OnceCell::new(), module: None }
    }

    pub fn with_module(lf_dir: &Path, module: Option<crate::slot_client::SlotClient>) -> Documents {
        Documents { module, ..Documents::new(lf_dir) }
    }

    fn write(&self, key: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.root.join(key);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// `put`: store the bytes; the stored file's descriptor
    /// (`documentStoreFileRef`).
    pub fn put(&self, tenant: &str, bytes: &[u8], name: &str, content_type: &str) -> Result<Obj, String> {
        if let Some(module) = &self.module {
            let params = obj! {
                "tenant" => Js::str(tenant),
                "name" => Js::str(name),
                "contentType" => Js::str(content_type),
                "bytes" => Js::str(crate::http_out::base64(bytes)),
            };
            return match module.call_text("files.put", params)? {
                Js::Obj(descriptor) => Ok(descriptor),
                other => Err(format!("{}: files.put answered {}, not a file's descriptor", module.label, other.to_json())),
            };
        }
        let key = stored_key(tenant, &uuid::Uuid::new_v4().to_string(), &path_segment(name))?;
        self.write(&key, bytes)?;
        Ok(obj! {
            "__brand" => Js::str("FileRef"),
            "name" => Js::str(name),
            "contentType" => Js::str(content_type),
            "size" => Js::Num(bytes.len().into()),
            "source" => Js::Obj(obj! { "store" => Js::str("document"), "objectUri" => Js::str(format!("{HANDLE_PREFIX}{key}")) }),
        })
    }

    /// `owns`: the handle names one of the tenant's stored documents.
    pub fn owns(&self, object_uri: &str, tenant: &str) -> bool {
        if let Some(module) = &self.module {
            // A failed answer owns nothing: the read is then refused.
            return matches!(module.call("files.owns", obj! { "objectUri" => Js::str(object_uri), "tenant" => Js::str(tenant) }), Ok(Js::Bool(true)));
        }
        key_of(object_uri).is_some_and(|key| key.starts_with(&format!("{}/", team_prefix(tenant))) && self.root.join(key).exists())
    }

    /// `open`: a stored document's bytes.
    pub fn open(&self, object_uri: &str) -> Result<Vec<u8>, String> {
        if let Some(module) = &self.module {
            use base64::Engine;
            let answer = module.call_text("files.open", obj! { "objectUri" => Js::str(object_uri) })?;
            let bytes = answer.get("bytes").and_then(Js::as_str).ok_or_else(|| format!("{}: files.open answered {}, not {{ bytes }}", module.label, answer.to_json()))?;
            return base64::engine::general_purpose::STANDARD.decode(bytes).map_err(|e| format!("{}: files.open: its bytes are not base64: {e}", module.label));
        }
        let path = key_of(object_uri).map(|key| self.root.join(key)).filter(|p| p.exists());
        let Some(path) = path else { return Err(format!("no stored document {object_uri} in {}", self.root.display())) };
        std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Expose files from the listener on `port` (`listen-fire serve`'s), which answers
    /// `/files/<id>` from `exposed`.
    pub fn serve_at(&self, port: u16) {
        let _ = self.serving.set(port);
    }

    /// An exposed file's bytes, by the id its URL names.
    pub fn exposed(&self, id: &str) -> Option<Vec<u8>> {
        exposed_file(&self.root.join(EXPOSED), id)
    }

    /// `expose`: the bytes at a URL an external can fetch.
    pub async fn expose(&self, bytes: &[u8]) -> Result<String, String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.write(&format!("{EXPOSED}/{id}"), bytes)?;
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
        let exposed = self.root.join(EXPOSED);
        tokio::task::spawn_local(crate::http::serve(listener, |_| 0, move |request| {
            let found = match request.path.strip_prefix("/files/") {
                Some(id) if request.method == "GET" => exposed_file(&exposed, id),
                _ => None,
            };
            async move {
                match found {
                    Some(bytes) => Response::bytes(200, bytes),
                    None => Response::bytes(404, Vec::new()),
                }
            }
        }));
        Ok(port)
    }
}

/// The key a new file is stored at: `movement-files/<tenant>/<id>/<segment>`.
/// A second guard behind `path_segment`: the key must be exactly those four
/// plain names, so a caller that skipped the cleaning (or a tenant that is
/// a path) still cannot write outside the file's own folder.
fn stored_key(tenant: &str, id: &str, segment: &str) -> Result<String, String> {
    let key = format!("{}/{id}/{segment}", team_prefix(tenant));
    let parts: Vec<&str> = key.split('/').collect();
    let plain = |s: &str| !s.is_empty() && s != "." && s != ".." && !s.contains('\\') && !s.contains('\0');
    let inside = parts.len() == 4 && parts.iter().all(|s| plain(s)) && Path::new(&key).components().all(|c| matches!(c, std::path::Component::Normal(_)));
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

/// The exposed file an id names: a uuid's characters only, never a path.
fn exposed_file(exposed: &Path, id: &str) -> Option<Vec<u8>> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return None;
    }
    std::fs::read(exposed.join(id)).ok()
}

/// The key a handle names: `/`-separated names, never a way out of the folder.
fn key_of(object_uri: &str) -> Option<&str> {
    let key = object_uri.strip_prefix(HANDLE_PREFIX)?;
    key.split('/').all(|s| !s.is_empty() && s != "." && s != "..").then_some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(documents.open(&uri).unwrap(), b"hello");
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
        assert_eq!(documents.open(&uri).unwrap(), b"bytes");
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
        assert_eq!(documents.open(&uri).unwrap(), b"old");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "serve")]
    /// A files module reached at its url, keeping documents in memory, whose
    /// request log the test reads back.
    fn fake_files_module() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let methods = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = methods.clone();
        std::thread::spawn(move || {
            let mut stored: Vec<(String, String, String)> = Vec::new();
            for mut stream in listener.incoming().flatten() {
                let mut received = Vec::new();
                let mut chunk = [0u8; 4096];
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
                let result = match method.as_str() {
                    "manifest" => crate::slot_server::manifest("acme_files", "files", &["files.put", "files.owns", "files.open"]),
                    "files.put" => {
                        let uri = format!("fake://{}", stored.len());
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
                let answer = Js::Obj(obj! { "ok" => Js::Bool(true), "result" => result }).to_json();
                write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len()).unwrap();
            }
        });
        (url, methods)
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_files_module_keeps_the_documents_instead_of_the_folder() {
        let (url, methods) = fake_files_module();
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None };
        let client = crate::slot_client::SlotClient::start("files", "acme_files", &process, &Default::default()).unwrap();
        let dir = std::env::temp_dir().join(format!("lf-docs-{}", uuid::Uuid::new_v4()));
        let documents = Documents::with_module(&dir, Some(client));
        let file = documents.put("local", b"hello", "a.txt", "text/plain").unwrap();
        let uri = file["source"].get("objectUri").and_then(Js::as_str).unwrap().to_string();
        assert!(documents.owns(&uri, "local"));
        assert!(!documents.owns(&uri, "other"));
        assert_eq!(documents.open(&uri).unwrap(), b"hello");
        // The manifest is read once, first, and checked against the protocol.
        assert_eq!(*methods.lock().unwrap(), ["manifest", "files.put", "files.owns", "files.owns", "files.open"]);
        assert!(!dir.join("files").exists(), "nothing was written to the project's folder");
    }
}
