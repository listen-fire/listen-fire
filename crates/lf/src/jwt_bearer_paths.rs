//! A `jwtBearer` credential through the paths a module is really started and
//! called by: the manifest read at start, and what one call carries, for a
//! WebAssembly module, a module served as its own process and one reached at
//! its URL. The rule functions are tested beside them (crate::oauth2); these
//! prove the rules are reached.

use std::rc::Rc;

use serde_json::json;

use crate::credential_calls::{CallOrigin, Sending, StateOf, Target, send};
use crate::externals::{External, ExternalManifest, Reach, Reached, Starting, start_external};
use crate::json::Js;
use crate::limiter::ModuleLimits;
use crate::secrets::{Binding, Credential, Credentials, Origin};

/// The design's Google service account, its key `private_key`.
const GOOGLE: &str = r#"{ "name": "gsa", "kind": "jwtBearer",
  "fields": [{ "name": "client_email", "secret": false }, { "name": "private_key" }, { "name": "subject", "secret": false, "optional": true }],
  "jwtBearer": { "key": "private_key", "algorithm": "RS256",
    "claims": { "iss": { "field": "client_email" }, "scope": { "text": "https://www.googleapis.com/auth/cloud-platform" } },
    "audience": "tokenAddress", "statementSeconds": 300,
    "tokenAddress": [{ "text": "https://oauth2.googleapis.com/token" }], "statementIn": "assertionForm",
    "answer": { "token": "access_token", "expiresIn": "expires_in" } } }"#;

/// Stands for the key: never a key, so nothing here could sign.
const THE_KEY: &str = "the-private-key-value";

/// What a declarer's manifest adds to the bare one: `credentials` and `settings`, as JSON members.
fn declaring(members: &str) -> String {
    format!("{{{members}}}")
}

fn on_one_thread<F: std::future::Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

/// The declarer fixture (crates/module-component/tests/fixture/declarer) loaded with its package's `hosts`:
/// its manifest declares `declared` (the JSON members its base URL override holds).
fn declarer(declared: &str, hosts: &[&str], any_host: bool) -> Rc<module_component::ComponentModule> {
    use module_component::{ComponentModule, Declaration, Declared, Loading, Reaches};
    static BUILT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let wasm = BUILT.get_or_init(|| {
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/declarer/build.mjs");
        let output = std::process::Command::new("node").arg(&script).output().expect("running node (needs Node and `pnpm install`)");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        std::path::PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
    });
    let reaches = Reaches { declared: hosts.iter().map(|h| h.to_string()).collect(), origins: Vec::new(), address_field: None, any_host };
    let mut loading = Loading::new(reaches, Declared { state: Declaration::Declared, files: Declaration::Declared });
    loading.base_url_override = Some(declared.to_string());
    Rc::new(ComponentModule::load(wasm, loading).unwrap())
}

/// The whole manifest answer a served declarer gives.
fn served_manifest(declared: &str) -> String {
    let mut manifest = json!({
        "protocolVersion": 2, "adapterType": "declarer", "displayName": "Declarer", "supportedTriggers": [], "methods": [],
        "runtimeCapabilities": { "traversal": { "incoming": false, "edgeProperties": false }, "resources": false },
    });
    let serde_json::Value::Object(more) = serde_json::from_str::<serde_json::Value>(declared).unwrap() else { panic!("declared members are an object") };
    manifest.as_object_mut().unwrap().extend(more);
    json!({ "ok": true, "result": manifest }).to_string()
}

/// A served declarer on 127.0.0.1: `manifest` is answered with `declared` over the bare manifest; any other
/// call with the envelope it was sent and its `authorization` header. Its port.
async fn served(declared: &str) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let manifest = served_manifest(declared);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::task::spawn_local(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let manifest = manifest.clone();
            tokio::task::spawn_local(async move {
                let mut read = Vec::new();
                let mut chunk = [0u8; 8192];
                let (head, body) = loop {
                    let n = stream.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    read.extend_from_slice(&chunk[..n]);
                    let Some(end) = read.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                    let head = String::from_utf8_lossy(&read[..end]).to_string();
                    let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                    let mut body = read[end + 4..].to_vec();
                    while body.len() < length {
                        let n = stream.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        body.extend_from_slice(&chunk[..n]);
                    }
                    break (head, body);
                };
                let envelope: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
                let answer = match envelope.get("method").and_then(serde_json::Value::as_str) {
                    Some("manifest") => manifest,
                    _ => {
                        let authorization = head.lines().find_map(|line| line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("authorization")).map(|(_, value)| value.trim().to_string()));
                        json!({ "ok": true, "result": { "settings": envelope.get("settings"), "credential": envelope.get("credential"), "authorization": authorization } }).to_string()
                    }
                };
                let reply = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len());
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    port
}

/// A served module's settings file: its name, how it is reached, and its `auth` field when it has one.
fn served_external(reached_by: &str, auth_field: Option<&str>) -> External {
    let auth = auth_field.map(|field| format!("auth:\n  kind: bearer\n  field: {field}\n")).unwrap_or_default();
    let manifest: ExternalManifest = serde_yaml::from_str(&format!("name: declarer\n{reached_by}\n{auth}")).unwrap();
    External { dir: std::env::temp_dir(), manifest, installed: None }
}

fn component_external() -> External {
    External { dir: std::env::temp_dir(), manifest: ExternalManifest::of_component("declarer", "@acme/declarer"), installed: None }
}

/// A module served as its own process, which says it answers at `port`.
fn process_at(port: u16) -> Reach {
    let launch = crate::module_hosts::Launch {
        program: "sh".into(),
        args: vec!["-c".into(), format!("echo listening {port}; sleep 30")],
        dir: std::env::temp_dir(),
        env: vec![("PATH".into(), std::env::var("PATH").unwrap_or_default())],
        start_timeout: std::time::Duration::from_secs(10),
        node: None,
    };
    Reach::Process(crate::module_hosts::ModuleProcess::isolated(&format!("declarer-{}", uuid::Uuid::new_v4()), launch))
}

/// The manifest read at start, as `listen-fire run` reads it: Ok, or the refusal.
async fn started(external: &External, reach: Reach, credentials: &Credentials) -> Result<(), String> {
    start_external(Starting { external, reach, package: None, served_address_field: None }, credentials, "local").await.map(drop)
}

/// A hand written entry: both the module's install and its credential.
fn hand_written(name: &str, fields: &[(&str, &str)]) -> Credentials {
    let fields = fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    vec![Credential { name: name.into(), external: "declarer".into(), binding: Binding::Legacy, fields, origin: Origin::default() }]
}

/// An entry made only from `LF_SECRET__<ENTRY>__<FIELD>` values.
fn from_the_environment(name: &str, fields: &[(&str, &str)]) -> Credentials {
    let mut env = vec![(format!("LF_SECRET__{}__EXTERNAL", name.to_uppercase()), "declarer".to_string())];
    env.extend(fields.iter().map(|(k, v)| (format!("LF_SECRET__{}__{}", name.to_uppercase(), k.to_uppercase()), v.to_string())));
    let mut credentials = Vec::new();
    crate::secrets::apply_environment(&mut credentials, &env).unwrap();
    credentials
}

/// One call of `reached` that names no credential, as `settings` declares them: what the module was sent.
async fn one_call(external: &External, reached: &Reached, settings: &[&str], credentials: &Credentials) -> Js {
    let declarations = crate::oauth2::declarations_of(&Js::parse(format!("{{\"credentials\": [{GOOGLE}]}}").as_bytes()).unwrap()).unwrap();
    let settings: Vec<String> = settings.iter().map(|s| s.to_string()).collect();
    let limits = ModuleLimits::default();
    let target = Target { external, reached, declarations: &declarations, methods: &[], settings: &settings, limits: &limits, inbound_url: None, served_address_field: None };
    let sending = Sending { tenant: "local", method: "describe", cache_scope_id: "s", params: json!({}), settings: None, kit_label: None, origin: CallOrigin::Command(StateOf::none()) };
    send(&target, credentials, None, None, sending).await.unwrap()
}

fn entry_name() -> String {
    format!("gsa{}", uuid::Uuid::new_v4().simple())
}

#[test]
fn a_setting_named_like_the_key_is_refused_when_the_manifest_is_read() {
    on_one_thread(async {
        let refusal = "CREDENTIAL_DECLARATION_REFUSED: module \"declarer\": settings: private_key names the key of the jwtBearer credential \"gsa\"; listen-fire signs with that field and does not send it to the module";
        let declared = declaring(&format!(r#""credentials": [{GOOGLE}], "settings": [{{ "name": "region" }}, {{ "name": "private_key" }}]"#));
        let component = Reach::Component(declarer(&declared, &["oauth2.googleapis.com"], false));
        assert_eq!(started(&component_external(), component, &Vec::new()).await.unwrap_err(), refusal);
        let port = served(&declared).await;
        let url = format!("http://127.0.0.1:{port}/");
        assert_eq!(started(&served_external(&format!("url: {url}"), None), Reach::Url(url), &Vec::new()).await.unwrap_err(), refusal);
        assert_eq!(started(&served_external("command: [node]", None), process_at(port), &Vec::new()).await.unwrap_err(), refusal);
    });
}

#[test]
fn a_position_arg_or_another_credentials_field_named_like_the_key_is_refused_when_the_manifest_is_read() {
    on_one_thread(async {
        let position = declaring(&format!(r#""credentials": [{GOOGLE}], "positionArgs": [{{ "name": "private_key", "optionsFrom": "listFolders" }}]"#));
        let port = served(&position).await;
        let url = format!("http://127.0.0.1:{port}/");
        assert_eq!(
            started(&served_external(&format!("url: {url}"), None), Reach::Url(url), &Vec::new()).await.unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"declarer\": positionArgs: private_key names the key of the jwtBearer credential \"gsa\"; listen-fire signs with that field and does not send it to the module"
        );
        let other = declaring(&format!(r#""credentials": [{{ "name": "plain", "kind": "static", "fields": [{{ "name": "private_key" }}] }}, {GOOGLE}]"#));
        let component = Reach::Component(declarer(&other, &["oauth2.googleapis.com"], false));
        assert_eq!(
            started(&component_external(), component, &Vec::new()).await.unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"declarer\": credentials.plain.fields: private_key names the key of the jwtBearer credential \"gsa\"; listen-fire signs with that field and does not send it to the module"
        );
    });
}

/// The manifest read refuses such a module; this is what a call carries if one were started all the same.
#[test]
fn the_key_is_never_among_the_settings_a_call_carries() {
    on_one_thread(async {
        let fields = [("private_key", THE_KEY), ("region", "eu"), ("client_email", "a@b.example")];
        for credentials in [hand_written(&entry_name(), &fields), from_the_environment(&entry_name(), &fields)] {
            let component = Reached::Component(declarer("{}", &[], false));
            let answer = one_call(&component_external(), &component, &["region", "private_key", "PRIVATE_KEY"], &credentials).await;
            assert_eq!(answer.get("settings").map(Js::to_json), Some(r#"{"region":"eu"}"#.to_string()), "a WebAssembly module");
            let port = served("{}").await;
            let url = format!("http://127.0.0.1:{port}/");
            let served_module = Reached::Served(crate::module_hosts::Lease::remote(&url));
            let answer = one_call(&served_external(&format!("url: {url}"), None), &served_module, &["region", "private_key", "PRIVATE_KEY"], &credentials).await;
            assert_eq!(answer.get("settings").map(Js::to_json), Some(r#"{"region":"eu"}"#.to_string()), "a served module");
        }
    });
}

#[test]
fn an_auth_field_naming_the_key_is_refused_when_the_manifest_is_read() {
    on_one_thread(async {
        let refusal = "CREDENTIAL_DECLARATION_REFUSED: module \"declarer\": auth.field: private_key names the key of the jwtBearer credential \"gsa\"; listen-fire signs with that field and does not send it to the module";
        let declared = declaring(&format!(r#""credentials": [{GOOGLE}]"#));
        let port = served(&declared).await;
        let url = format!("http://127.0.0.1:{port}/");
        let credentials = hand_written(&entry_name(), &[("private_key", THE_KEY)]);
        let at_url = served_external(&format!("url: {url}"), Some("private_key"));
        assert_eq!(started(&at_url, Reach::Url(url), &credentials).await.unwrap_err(), refusal, "a module at its URL");
        let process = served_external("command: [node]", Some("private_key"));
        assert_eq!(started(&process, process_at(port), &credentials).await.unwrap_err(), refusal, "a module served as its own process");
    });
}

/// The manifest read refuses such a module; this is what a call does if one were started all the same.
#[test]
fn the_key_is_never_the_bearer() {
    on_one_thread(async {
        let port = served("{}").await;
        let url = format!("http://127.0.0.1:{port}/");
        let served_module = Reached::Served(crate::module_hosts::Lease::remote(&url));
        let external = served_external(&format!("url: {url}"), Some("private_key"));
        let credentials = hand_written(&entry_name(), &[("private_key", THE_KEY)]);
        let declarations = crate::oauth2::declarations_of(&Js::parse(format!("{{\"credentials\": [{GOOGLE}]}}").as_bytes()).unwrap()).unwrap();
        let limits = ModuleLimits::default();
        let target = Target { external: &external, reached: &served_module, declarations: &declarations, methods: &[], settings: &[], limits: &limits, inbound_url: None, served_address_field: None };
        let sending = || Sending { tenant: "local", method: "describe", cache_scope_id: "s", params: json!({}), settings: None, kit_label: None, origin: CallOrigin::Command(StateOf::none()) };
        let refused: String = send(&target, &credentials, None, credentials.first(), sending()).await.unwrap_err().into();
        assert_eq!(refused, "external \"declarer\" sends its credential's private_key as the bearer, which is the key of a jwtBearer credential; listen-fire does not send it to the module");
        // Before any declaration is read (the start's manifest call), a value shaped like a private key is not sent either.
        let pem = hand_written(&entry_name(), &[("private_key", "-----BEGIN PRIVATE KEY-----\nnot-a-key\n-----END PRIVATE KEY-----\n")]);
        let bare = Target { declarations: &[], ..target };
        let refused: String = send(&bare, &pem, None, pem.first(), sending()).await.unwrap_err().into();
        assert_eq!(refused, "external \"declarer\" sends its credential's private_key as the bearer, and it holds a private key; listen-fire does not send a private key as a bearer");
        assert!(started(&external, Reach::Url(url), &pem).await.unwrap_err().contains("holds a private key"), "the start's manifest call");
    });
}

/// A field the host reads as its own configuration would move where a statement goes (`oauth_token_url`)
/// or rebind the entry (`module`, `credential`); only the base URL field stays a module's to declare.
#[test]
fn a_process_modules_jwt_bearer_credential_cannot_declare_a_configuration_field() {
    on_one_thread(async {
        for field in ["oauth_token_url", "module", "credential", "client_id", "Outgoing_Token"] {
            let fields = format!(r#"[{{ "name": "client_email", "secret": false }}, {{ "name": "private_key" }}, {{ "name": "{field}", "secret": false, "optional": true }}]"#);
            let credential = GOOGLE.replacen(r#""fields": [{ "name": "client_email", "secret": false }, { "name": "private_key" }, { "name": "subject", "secret": false, "optional": true }]"#, &format!(r#""fields": {fields}"#), 1);
            let port = served(&declaring(&format!(r#""credentials": [{credential}]"#))).await;
            assert_eq!(
                started(&served_external("command: [node]", None), process_at(port), &Vec::new()).await.unwrap_err(),
                format!("CREDENTIAL_DECLARATION_REFUSED: module \"declarer\": credentials.fields: {field} is read by listen-fire as its user's configuration, so a jwtBearer credential cannot declare it"),
                "{field}"
            );
        }
        let base_url = GOOGLE.replacen(r#"{ "name": "subject", "secret": false, "optional": true }"#, r#"{ "name": "baseUrl", "secret": false, "optional": true }"#, 1);
        let port = served(&declaring(&format!(r#""credentials": [{base_url}]"#))).await;
        assert_eq!(started(&served_external("command: [node]", None), process_at(port), &Vec::new()).await, Ok(()), "the base URL field is the module's to declare");
    });
}

#[test]
fn a_module_reached_at_a_url_is_on_this_machine_only_at_a_loopback_address_or_socket() {
    use crate::oauth2::Reaching;
    for url in ["http://127.0.0.1:4100/", "http://localhost:4100/", "http://[::1]:4100/", "https://127.0.0.1/", "unix:/tmp/lf-module.sock"] {
        assert!(matches!(Reach::Url(url.into()).reaching(), Reaching::Url { this_machine: true }), "{url}");
    }
    for url in ["https://modules.example/", "http://10.0.0.1:4100/", "https://127.0.0.1.example/"] {
        assert!(matches!(Reach::Url(url.into()).reaching(), Reaching::Url { this_machine: false }), "{url}");
    }
    on_one_thread(async {
        let port = served(&declaring(&format!(r#""credentials": [{GOOGLE}]"#))).await;
        let url = format!("http://127.0.0.1:{port}/");
        assert_eq!(started(&served_external(&format!("url: {url}"), None), Reach::Url(url), &Vec::new()).await, Ok(()));
    });
}

/// GOOGLE with its token address's parts replaced by `parts`.
fn google_posting_to(parts: &str) -> String {
    GOOGLE.replacen(r#""tokenAddress": [{ "text": "https://oauth2.googleapis.com/token" }]"#, &format!(r#""tokenAddress": {parts}"#), 1)
}

const NOT_A_WHOLE_ORIGIN: &str = "CREDENTIAL_DECLARATION_REFUSED: module \"declarer\": credentials.jwtBearer.tokenAddress: the first part must be fixed text that starts with the whole origin, https://host/";
const NOT_HTTPS: &str = "CREDENTIAL_DECLARATION_REFUSED: module \"declarer\": credentials.jwtBearer.tokenAddress: the address must be https; plain http is taken only from the install's oauth_token_url";

/// Each declaration that breaks a rule of the token address, with its refusal, for every kind of module.
fn breaking_every_kind() -> Vec<(String, &'static str)> {
    vec![
        (google_posting_to(r#"[{ "text": "https://oauth2.googleapis.com" }]"#), NOT_A_WHOLE_ORIGIN),
        (google_posting_to(r#"[{ "field": "client_email" }, { "text": "/token" }]"#), NOT_A_WHOLE_ORIGIN),
        (google_posting_to(r#"[{ "text": "https://user@oauth2.googleapis.com/token" }]"#), NOT_A_WHOLE_ORIGIN),
        (google_posting_to(r#"[{ "text": "http://oauth2.googleapis.com/token" }]"#), NOT_HTTPS),
    ]
}

#[test]
fn a_webassembly_modules_token_address_is_held_to_every_rule_when_its_manifest_is_read() {
    on_one_thread(async {
        let listed = ["oauth2.googleapis.com"];
        for (credential, refusal) in breaking_every_kind() {
            let component = Reach::Component(declarer(&declaring(&format!(r#""credentials": [{credential}]"#)), &listed, false));
            assert_eq!(started(&component_external(), component, &Vec::new()).await.unwrap_err(), refusal, "{credential}");
        }
        let google = declaring(&format!(r#""credentials": [{GOOGLE}]"#));
        let unlisted = Reach::Component(declarer(&google, &["www.googleapis.com"], false));
        assert_eq!(
            started(&component_external(), unlisted, &Vec::new()).await.unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"declarer\": credentials.jwtBearer.tokenAddress: oauth2.googleapis.com is not among the hosts @acme/declarer lists"
        );
        let any_host = Reach::Component(declarer(&google, &listed, true));
        assert_eq!(
            started(&component_external(), any_host, &Vec::new()).await.unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"declarer\": credentials.kind: @acme/declarer may reach any host, so it cannot declare a jwtBearer credential, whose token it would be sent"
        );
        assert_eq!(started(&component_external(), Reach::Component(declarer(&google, &listed, false)), &Vec::new()).await, Ok(()));
        // The operator's install override may name a host the package does not list, or plain http to this machine.
        for moved in ["https://unlisted.example/token", "http://127.0.0.1:9/token"] {
            let install = hand_written(&entry_name(), &[("oauth_token_url", moved)]);
            assert_eq!(started(&component_external(), Reach::Component(declarer(&google, &listed, false)), &install).await, Ok(()), "{moved}");
        }
    });
}

#[test]
fn a_served_modules_token_address_is_held_to_every_rule_when_its_manifest_is_read() {
    on_one_thread(async {
        for (credential, refusal) in breaking_every_kind() {
            let port = served(&declaring(&format!(r#""credentials": [{credential}]"#))).await;
            let url = format!("http://127.0.0.1:{port}/");
            assert_eq!(started(&served_external(&format!("url: {url}"), None), Reach::Url(url), &Vec::new()).await.unwrap_err(), refusal, "at its URL: {credential}");
            assert_eq!(started(&served_external("command: [node]", None), process_at(port), &Vec::new()).await.unwrap_err(), refusal, "as a process: {credential}");
        }
    });
}

/// GOOGLE, its token address the operator's override `address` (a fake on loopback), and one more
/// declared field, `project`, which no claim reads.
fn google_posting_at(address: &str) -> Vec<crate::oauth2::Declaration> {
    let google = GOOGLE.replacen(r#"{ "name": "private_key" },"#, r#"{ "name": "private_key" }, { "name": "project", "secret": false, "optional": true },"#, 1);
    let mut declarations = crate::oauth2::declarations_of(&Js::parse(format!("{{\"credentials\": [{google}]}}").as_bytes()).unwrap()).unwrap();
    let crate::oauth2::DeclarationKind::JwtBearer(jwt) = &mut declarations[0].kind else { panic!("GOOGLE is a jwtBearer credential") };
    crate::oauth2::token_address_override("declarer", jwt, address).unwrap();
    declarations
}

/// One `describe` of a served declarer as `credentials[0]`, the credential bound to `gsa`: what it was sent,
/// or why the call failed.
async fn one_call_as(declarations: &[crate::oauth2::Declaration], settings: &[&str], credentials: &Credentials) -> Result<Js, String> {
    let port = served("{}").await;
    let url = format!("http://127.0.0.1:{port}/");
    let reached = Reached::Served(crate::module_hosts::Lease::remote(&url));
    let external = served_external(&format!("url: {url}"), None);
    let settings: Vec<String> = settings.iter().map(|s| s.to_string()).collect();
    let limits = ModuleLimits::default();
    let target = Target { external: &external, reached: &reached, declarations, methods: &[], settings: &settings, limits: &limits, inbound_url: None, served_address_field: None };
    let sending = Sending { tenant: "local", method: "describe", cache_scope_id: "s", params: json!({}), settings: None, kit_label: None, origin: CallOrigin::Command(StateOf::none()) };
    send(&target, credentials, credentials.first(), None, sending).await.map_err(String::from)
}

/// A hand written entry bound to the declared credential `gsa`.
fn bound(name: &str, fields: &[(&str, &str)]) -> Credentials {
    let mut credentials = hand_written(name, fields);
    credentials[0].binding = Binding::Credential("gsa".into());
    credentials
}

/// `bound`, its entry holding the pin of `declarations[0]` as `credential add` writes it.
fn pinned(declarations: &[crate::oauth2::Declaration], name: &str, fields: &[(&str, &str)]) -> Credentials {
    let mut credentials = bound(name, fields);
    credentials[0].fields.extend(crate::token_pin::pin_of(&declarations[0], "declarer").unwrap().fields());
    credentials
}

fn test_key() -> String {
    crate::jwt_bearer::fake::key("pkcs8_2048.pem")
}

#[test]
fn a_call_is_sent_the_token_the_host_made_and_never_the_key() {
    on_one_thread(async {
        use crate::jwt_bearer::fake::{Reply, token_address};
        let (port, seen) = token_address(vec![Reply::Answer { status: 200, body: json!({ "access_token": "ya29.made", "expires_in": 3599 }).to_string() }]).await;
        let declarations = google_posting_at(&format!("http://127.0.0.1:{port}/token"));
        let key = test_key();
        let credentials = pinned(&declarations, &entry_name(), &[("client_email", "wake@p.example"), ("private_key", &key)]);
        let answer = one_call_as(&declarations, &[], &credentials).await.unwrap();
        let credential = answer.get("credential").unwrap();
        assert_eq!(credential.get("fields").and_then(|f| f.get("access_token")).and_then(Js::as_str), Some("ya29.made"));
        assert!(credential.get("fields").and_then(|f| f.get("private_key")).is_none());
        assert!(!answer.to_json().contains("PRIVATE KEY"));
        assert_eq!(seen.borrow().len(), 1);
        // The token made is kept: the next call makes no other.
        one_call_as(&declarations, &[], &credentials).await.unwrap();
        assert_eq!(seen.borrow().len(), 1);
    });
}

#[test]
fn an_adapter_field_holding_a_private_key_fails_the_call_at_send() {
    on_one_thread(async {
        use crate::jwt_bearer::fake::{Reply, token_address};
        let (port, seen) = token_address(vec![Reply::Answer { status: 200, body: json!({ "access_token": "ya29.made", "expires_in": 3599 }).to_string() }]).await;
        let declarations = google_posting_at(&format!("http://127.0.0.1:{port}/token"));
        let key = test_key();
        // A key under another declared field, which the module is sent.
        let credentials = pinned(&declarations, &entry_name(), &[("client_email", "wake@p.example"), ("private_key", &key), ("project", &key)]);
        let refused = one_call_as(&declarations, &[], &credentials).await.unwrap_err();
        assert_eq!(refused, "PRIVATE_KEY_IN_FIELD: the field project holds a private key; declarer is sent every field but private_key");
        assert!(!refused.contains("BEGIN"));
        // A Google key file there.
        let file = json!({ "type": "service_account", "client_email": "a@b.example", "private_key": "elided" }).to_string();
        let credentials = pinned(&declarations, &entry_name(), &[("client_email", "wake@p.example"), ("private_key", &key), ("project", &file)]);
        let refused = one_call_as(&declarations, &[], &credentials).await.unwrap_err();
        assert_eq!(refused, "PRIVATE_KEY_IN_FIELD: the field project holds a private key; declarer is sent every field but private_key");
        // A key under a field a claim reads is not put in the statement either: the call is refused before.
        let credentials = pinned(&declarations, &entry_name(), &[("client_email", &key), ("private_key", &key)]);
        let refused = one_call_as(&declarations, &[], &credentials).await.unwrap_err();
        assert_eq!(refused, "PRIVATE_KEY_IN_FIELD: the field client_email holds a private key; declarer is sent every field but private_key");
        // A setting, for a module that declares no jwtBearer credential at all.
        let credentials = hand_written(&entry_name(), &[("region", &key)]);
        let refused = one_call_as(&[], &["region"], &credentials).await.unwrap_err();
        assert_eq!(refused, "PRIVATE_KEY_IN_FIELD: the setting region holds a private key; declarer is sent every setting it declares");
        // A static credential's field, as a declaration changed to another kind would leave it.
        let plain = crate::oauth2::declarations_of(&Js::parse(br#"{"credentials": [{ "name": "gsa", "kind": "static", "fields": [{ "name": "private_key" }] }]}"#).unwrap()).unwrap();
        let credentials = bound(&entry_name(), &[("private_key", &key)]);
        let refused = one_call_as(&plain, &[], &credentials).await.unwrap_err();
        assert_eq!(refused, "PRIVATE_KEY_IN_FIELD: the field private_key holds a private key; declarer is sent every field");
        assert_eq!(seen.borrow().len(), 0, "no exchange is made for an entry whose call is then refused");
    });
}

#[test]
fn an_environment_entry_never_connected_with_a_private_key_in_a_field_fails_the_call() {
    on_one_thread(async {
        use crate::jwt_bearer::fake::{Reply, token_address};
        let (port, _) = token_address(vec![Reply::Answer { status: 200, body: json!({ "access_token": "ya29.made", "expires_in": 3599 }).to_string() }]).await;
        let declarations = google_posting_at(&format!("http://127.0.0.1:{port}/token"));
        let key = test_key();
        let pin = crate::token_pin::pin_of(&declarations[0], "declarer").unwrap();
        let mut credentials = from_the_environment(
            &entry_name(),
            &[("client_email", "wake@p.example"), ("private_key", &key), ("project", &key), ("lf_token_declaration", &pin.digest), ("lf_token_key_field", &pin.key_field)],
        );
        credentials[0].binding = Binding::Credential("gsa".into());
        let refused = one_call_as(&declarations, &[], &credentials).await.unwrap_err();
        assert_eq!(refused, "PRIVATE_KEY_IN_FIELD: the field project holds a private key; declarer is sent every field but private_key");
    });
}

#[test]
fn an_environment_access_token_is_refused() {
    on_one_thread(async {
        use crate::jwt_bearer::fake::{Reply, token_address};
        let (port, seen) = token_address(vec![Reply::Answer { status: 200, body: json!({ "access_token": "ya29.made", "expires_in": 3599 }).to_string() }]).await;
        let declarations = google_posting_at(&format!("http://127.0.0.1:{port}/token"));
        let key = test_key();
        for field in ["access_token", "expires_at"] {
            let name = entry_name();
            let mut credentials = from_the_environment(&name, &[("client_email", "wake@p.example"), ("private_key", &key), (field, "set-by-hand")]);
            credentials[0].binding = Binding::Credential("gsa".into());
            assert_eq!(
                one_call_as(&declarations, &[], &credentials).await.unwrap_err(),
                format!("credential \"{name}\" is a jwtBearer credential; listen-fire makes its token, so LF_SECRET__{}__{} is refused", name.to_uppercase(), field.to_uppercase())
            );
        }
        assert!(seen.borrow().is_empty());
    });
}

#[test]
fn a_pin_mismatch_refuses_the_next_exchange_and_a_held_token_is_used_until_it_ends() {
    on_one_thread(async {
        use crate::jwt_bearer::fake::{Reply, token_address};
        use crate::secrets_family::{iso_instant, now_ms};
        let (port, seen) = token_address(vec![Reply::Answer { status: 200, body: json!({ "access_token": "ya29.new", "expires_in": 3599 }).to_string() }]).await;
        let declarations = google_posting_at(&format!("http://127.0.0.1:{port}/token"));
        let key = test_key();
        let holding = |ends: &str| -> Vec<(String, String)> {
            [("client_email", "wake@p.example"), ("private_key", key.as_str()), ("access_token", "ya29.held"), ("expires_at", ends), ("lf_token_declaration", "approved-for-another-declaration")]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let fields = holding(&iso_instant(now_ms() + 600_000));
        let held: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let answer = one_call_as(&declarations, &[], &bound(&entry_name(), &held)).await.unwrap();
        assert_eq!(answer.get("credential").and_then(|c| c.get("fields")).and_then(|f| f.get("access_token")).and_then(Js::as_str), Some("ya29.held"), "a token already held is used");
        assert!(seen.borrow().is_empty());
        // Once it has ended, the next exchange is refused.
        let fields = holding(&iso_instant(now_ms() - 1_000));
        let ended: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let name = entry_name();
        let refused = one_call_as(&declarations, &[], &bound(&name, &ended)).await.unwrap_err();
        assert_eq!(
            refused,
            format!(
                "refreshing credential \"{name}\" failed: TOKEN_DECLARATION_CHANGED: declarer's credential \"{name}\" declares a token address or claims that were not approved at connect: run listen-fire connect declarer again, or set LF_SECRET__{}__LF_TOKEN_DECLARATION to what listen-fire connect declarer --print-pin prints",
                name.to_uppercase()
            )
        );
        // And a credential that holds no token and no pin makes none before its first call.
        let never = entry_name();
        let refused = one_call_as(&declarations, &[], &bound(&never, &[("client_email", "wake@p.example"), ("private_key", &key)])).await.unwrap_err();
        assert!(refused.contains("TOKEN_DECLARATION_CHANGED"), "{refused}");
        assert!(seen.borrow().is_empty());
    });
}

/// At a module's first call no declaration has been read; the key field's name `credential add` stored on the
/// entry withholds it all the same, as the bearer and as a setting, whatever the value looks like.
#[test]
fn the_stored_key_field_is_withheld_before_any_declaration_is_read() {
    on_one_thread(async {
        let port = served("{}").await;
        let url = format!("http://127.0.0.1:{port}/");
        let served_module = Reached::Served(crate::module_hosts::Lease::remote(&url));
        let stored = [("private_key", THE_KEY), ("region", "eu"), ("lf_token_key_field", "private_key")];
        let credentials = hand_written(&entry_name(), &stored);
        let as_bearer = served_external(&format!("url: {url}"), Some("private_key"));
        assert_eq!(
            started(&as_bearer, Reach::Url(url.clone()), &credentials).await.unwrap_err(),
            "external \"declarer\" sends its credential's private_key as the bearer, which is the key of a jwtBearer credential; listen-fire does not send it to the module",
            "the start's manifest call"
        );
        let external = served_external(&format!("url: {url}"), None);
        let settings = ["region".to_string(), "private_key".to_string()];
        let limits = ModuleLimits::default();
        let bare = Target { external: &external, reached: &served_module, declarations: &[], methods: &[], settings: &settings, limits: &limits, inbound_url: None, served_address_field: None };
        for credentials in [credentials, from_the_environment(&entry_name(), &stored)] {
            let sending = Sending { tenant: "local", method: "describe", cache_scope_id: "s", params: json!({}), settings: None, kit_label: None, origin: CallOrigin::Command(StateOf::none()) };
            let answer = send(&bare, &credentials, None, None, sending).await.unwrap();
            assert_eq!(answer.get("settings").map(Js::to_json), Some(r#"{"region":"eu"}"#.to_string()));
        }
    });
}

/// A module installed as `crm_wake`, written `@acme/wake@1`: the entry's key is not the package's name.
fn installed_under_another_name() -> External {
    External { dir: std::env::temp_dir(), manifest: serde_yaml::from_str("name: crm_wake\nmodule: \"@acme/wake@1\"\n").unwrap(), installed: None }
}

/// One `describe` of a served module installed as `external`, `credentials` the secrets: what it was sent, or why it failed.
async fn one_call_of(external: &External, declarations: &[crate::oauth2::Declaration], credentials: &Credentials) -> Result<Js, String> {
    let port = served("{}").await;
    let reached = Reached::Served(crate::module_hosts::Lease::remote(&format!("http://127.0.0.1:{port}/")));
    let limits = ModuleLimits::default();
    let target = Target { external, reached: &reached, declarations, methods: &[], settings: &[], limits: &limits, inbound_url: None, served_address_field: None };
    let sending = Sending { tenant: "local", method: "describe", cache_scope_id: "s", params: json!({}), settings: None, kit_label: None, origin: CallOrigin::Command(StateOf::none()) };
    send(&target, credentials, credentials.first(), None, sending).await.map_err(String::from)
}

/// The pin `connect` decides on for a module installed under another name than it is written under is the pin the
/// call checks: the one digest names the written module, so a token is made, and a pin made under the entry's key
/// is refused at the call.
#[test]
fn the_pin_connect_decides_on_is_the_pin_a_call_checks_for_a_module_installed_under_another_name() {
    on_one_thread(async {
        use crate::jwt_bearer::fake::{Reply, token_address};
        let (port, seen) = token_address(vec![Reply::Answer { status: 200, body: json!({ "access_token": "ya29.made", "expires_in": 3599 }).to_string() }]).await;
        let declarations = google_posting_at(&format!("http://127.0.0.1:{port}/token"));
        let external = installed_under_another_name();
        let key = test_key();
        // An entry connect would write a pin on: it holds no pin yet, and the secrets file holds it.
        let name = entry_name();
        let held = |name: &str, pin: Option<&crate::token_pin::Pin>| -> Credentials {
            let mut credentials = bound(name, &[("client_email", "wake@p.example"), ("private_key", &key)]);
            credentials[0].external = "crm_wake".into();
            credentials[0].origin = Origin { slot_ref: Some(name.to_string()), env_fields: Default::default() };
            credentials[0].fields.extend(pin.map(crate::token_pin::Pin::fields).unwrap_or_default());
            credentials
        };
        let before = held(&name, None);
        let facts = crate::connect::ManifestFacts { declarations: declarations.clone(), answer: Js::Null, address_field: None };
        let mut prompter = crate::prompt::Prompter::from_lines("", false);
        let mut interview = crate::connect::Interview::new(&mut prompter, true);
        let options = crate::connect::ConnectOptions { yes: true, ..Default::default() };
        let approved = crate::connect::token_approvals(&before, &external, &facts, &mut interview, &options).await.unwrap();
        let [(entry, pin)] = approved.as_slice() else { panic!("one entry is approved: {}", approved.len()) };
        assert_eq!(entry.name, name);
        assert_eq!(pin, &crate::token_pin::pin_of(&declarations[0], "@acme/wake").unwrap(), "approved for the written name");
        assert_ne!(pin.digest, crate::token_pin::pin_of(&declarations[0], "crm_wake").unwrap().digest);

        let answer = one_call_of(&external, &declarations, &held(&name, Some(pin))).await.unwrap();
        assert_eq!(answer.get("credential").and_then(|c| c.get("fields")).and_then(|f| f.get("access_token")).and_then(Js::as_str), Some("ya29.made"));
        assert_eq!(seen.borrow().len(), 1);

        // An entry approved under the key of the entry is not what the call checks (another entry, which holds no token yet).
        let under_the_key = crate::token_pin::pin_of(&declarations[0], "crm_wake").unwrap();
        let refused = one_call_of(&external, &declarations, &held(&entry_name(), Some(&under_the_key))).await.unwrap_err();
        assert!(refused.contains("TOKEN_DECLARATION_CHANGED"), "{refused}");
        assert_eq!(seen.borrow().len(), 1, "no second exchange");
    });
}

/// Two entries of one module are each approved on their own: the pin is stored on the entry, so one entry's pin
/// makes no token for another that holds none.
#[test]
fn two_entries_of_one_module_each_need_their_own_approval() {
    on_one_thread(async {
        use crate::jwt_bearer::fake::{Reply, token_address};
        let (port, seen) = token_address(vec![Reply::Answer { status: 200, body: json!({ "access_token": "ya29.first", "expires_in": 3599 }).to_string() }]).await;
        let declarations = google_posting_at(&format!("http://127.0.0.1:{port}/token"));
        let external = installed_under_another_name();
        let key = test_key();
        let (approved, unapproved) = (entry_name(), entry_name());
        let entry = |name: &str, pin: Option<&crate::token_pin::Pin>| {
            let mut credential = bound(name, &[("client_email", "wake@p.example"), ("private_key", &key)]).remove(0);
            credential.external = "crm_wake".into();
            credential.fields.extend(pin.map(crate::token_pin::Pin::fields).unwrap_or_default());
            credential
        };
        let pin = crate::token_pin::pin_for(&declarations[0], &external).unwrap();
        let credentials: Credentials = vec![entry(&approved, Some(&pin)), entry(&unapproved, None)];
        // The one that was approved makes its token.
        let made = one_call_of(&external, &declarations, &credentials).await.unwrap();
        assert_eq!(made.get("credential").and_then(|c| c.get("fields")).and_then(|f| f.get("access_token")).and_then(Js::as_str), Some("ya29.first"));
        // The other, next to it in the same secrets, is refused by name and makes none.
        let other: Credentials = vec![entry(&approved, Some(&pin)), entry(&unapproved, None)].into_iter().rev().collect();
        let refused = one_call_of(&external, &declarations, &other).await.unwrap_err();
        assert!(refused.contains("TOKEN_DECLARATION_CHANGED") && refused.contains(&unapproved), "{refused}");
        assert_eq!(seen.borrow().len(), 1, "one exchange, for the entry that was approved");
    });
}
