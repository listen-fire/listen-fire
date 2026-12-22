//! `modules publish`: the registry entry a module's folder makes, as `listen-fire add` reads it.
//! The entry it builds is held by a test to be what `Entry::of_image_manifest` reads back; the
//! protocol the module states of itself is read by starting it, with no network.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use module_component::{ComponentModule, Connecting, Contract, Loading, Reaches};
use serde_json::{json, Map, Value};

use crate::capabilities::{declared_names, Capability};
use crate::check::LOCAL_TENANT;
use crate::connect::external_name_of;
use crate::installed::{escaped, short, shown, ModuleManifest, Refusal};
use crate::core::Slot;
use crate::json::Js;
use crate::module_name::{role_not_supported, Doing, ModuleName};
use crate::module_source::Address;
use crate::protocol::{call_component_carrying, protocol_standing, Call, Carried, Module, Package, RpcError, Speaker};
use crate::registry::{is_tag, sha256_of, token_variable, Blob, Client, ManifestPut, Reference, Tagged, IMAGE_MANIFEST, MODULE_ANNOTATION, MOST_COMPONENT_BYTES, WASM_CONFIG, WASM_FILE};

/// A module's folder as its `package.json` states it.
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleFolder {
    pub folder: PathBuf,
    pub name: String,
    /// The role the package says the module fills; `name` stays the plain `@scope/name`.
    pub role: Option<Slot>,
    pub version: semver::Version,
    pub wasm: PathBuf,
    pub reaches: Vec<String>,
    /// Why the module cannot name its hosts (`lf.reachesAnyHost`), copied into the manifest unchanged.
    pub reaches_any_host: Option<String>,
    /// The credential field that holds its address (`lf.addressField`), copied into the manifest unchanged.
    pub address_field: Option<String>,
    pub capabilities: Vec<Capability>,
    pub source_url: Option<String>,
}

impl ModuleFolder {
    /// `role=@scope/name` for a module that fills a role, the plain name for any other.
    pub fn written(&self) -> String {
        let name = ModuleName::parse(&self.name).expect("a package's lf.name is a module name once its folder is read");
        ModuleName { role: self.role, ..name }.written()
    }
}

/// What the module says of itself when started, which no file in its folder can say.
#[derive(Debug, Clone, PartialEq)]
pub struct Stated {
    pub protocol: u64,
    pub protocol_minor: u64,
    pub named: Named,
}

/// How the module named itself in its manifest answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Named {
    /// An adapter or a plugin: the type its programs connect it as, compared with the package's name by `name_agrees`.
    AdapterType(String),
    /// A module that fills a role: its role and name were compared with the package's as its answer was read.
    RoleAndName,
}

fn refusal(code: &'static str, message: String) -> Refusal {
    Refusal { code, message }
}

fn missing_from_manifest(field: &str) -> Refusal {
    refusal("PUBLISH_COMPONENT_REFUSED", format!("its manifest names no {field}"))
}

fn not_a_whole_number(field: &str) -> Refusal {
    refusal("PUBLISH_COMPONENT_REFUSED", format!("its manifest's {field} is not a whole number"))
}

/// A field that is absent is None; one that is present must be a whole number, not a fraction, a negative or text.
fn whole_number(answer: &Js, field: &str) -> Result<Option<u64>, Refusal> {
    match answer.get(field) {
        None => Ok(None),
        Some(Js::Num(n)) => n.as_u64().map(Some).ok_or_else(|| not_a_whole_number(field)),
        Some(Js::Null | Js::Bool(_) | Js::Str(_) | Js::Arr(_) | Js::Obj(_)) => Err(not_a_whole_number(field)),
    }
}

impl Stated {
    /// The reason is the whole of the message: the row's `<path>` is not known here, so the caller words the refusal around it.
    /// It reads each field by its own type, so the result does not depend on the protocol standing having been checked first.
    pub fn of_answer(answer: &Js) -> Result<Stated, Refusal> {
        let protocol = whole_number(answer, "protocolVersion")?.ok_or_else(|| missing_from_manifest("protocolVersion"))?;
        let protocol_minor = whole_number(answer, "protocolMinor")?.unwrap_or(0);
        let adapter_type = match answer.get("adapterType") {
            None => return Err(missing_from_manifest("adapterType")),
            Some(Js::Str(text)) => text.clone(),
            Some(Js::Null | Js::Bool(_) | Js::Num(_) | Js::Arr(_) | Js::Obj(_)) => {
                return Err(refusal("PUBLISH_COMPONENT_REFUSED", "its manifest's adapterType is not text".to_string()));
            }
        };
        Ok(Stated { protocol, protocol_minor, named: Named::AdapterType(adapter_type) })
    }

    /// A module that fills a role answers as every installed one does (crate::slot_client::role_answer, the one
    /// place such an answer is read): its slot must be the package's `lf.role` and its name the package's `lf.name`.
    pub fn of_role_answer(answer: &Js, role: crate::slot_client::RoleAnswer<'_>) -> Result<Stated, Refusal> {
        crate::slot_client::role_answer(role, answer).map_err(|refused| refusal("PUBLISH_COMPONENT_REFUSED", refused.message))?;
        let protocol = whole_number(answer, "protocolVersion")?.ok_or_else(|| missing_from_manifest("protocolVersion"))?;
        let protocol_minor = whole_number(answer, "protocolMinor")?.unwrap_or(0);
        Ok(Stated { protocol, protocol_minor, named: Named::RoleAndName })
    }
}

/// The module's adapter type is the name its programs connect it by, or every install fails at its first start.
pub fn name_agrees(module: &ModuleFolder, stated: &Stated) -> Result<(), Refusal> {
    let external = external_name_of(&module.name);
    let adapter_type = match &stated.named {
        Named::AdapterType(adapter_type) => adapter_type,
        Named::RoleAndName => return Ok(()),
    };
    if *adapter_type == external {
        return Ok(());
    }
    Err(refusal(
        "PUBLISH_NAME_DISAGREES",
        format!(
            "{}/package.json names the module {}, so programs connect it as \"{}\", but the module calls itself \"{}\". Make the two agree.",
            in_folder(&module.folder),
            shown(&module.name),
            shown(&external),
            shown(adapter_type)
        ),
    ))
}

/// What publish starts: the file's bytes as read once, and the folder they came from.
pub struct Starting<'a> {
    pub module: &'a ModuleFolder,
    pub bytes: &'a [u8],
}

/// A manifest is static, so a module that has not answered in this long is not going to, and publish
/// usually runs in a build job that a pull request's module could otherwise hold for the default five minutes.
const MANIFEST_CALL_LIMIT: Duration = Duration::from_secs(30);

/// Asking for the manifest needs no host, and a module that reached one while publish waits would run
/// code from a pull request with this machine's network, so none is granted (not even the module's own).
fn starting_loading(limit: Duration) -> Loading {
    Loading {
        cache_dir: crate::externals::cache_dir().map(|dir| dir.join("components")),
        // The component enforces its own deadline too, but its refusal advises lf.yaml's `callTimeout`, which
        // does not apply to publish; publish's own timer fires first and the component's is only a backstop.
        call_deadline: crate::role_contract::after_deadline(limit),
        ..Loading::new(Reaches::default(), lends_nothing_per_call())
    }
}

/// A module asked its manifest by publish or `modules show` is lent no state and no files.
fn lends_nothing_per_call() -> module_component::Declared {
    use module_component::Declaration;
    let refused = |what: &str| Declaration::NotDeclared(format!("a module asked its manifest is lent no {what}"));
    module_component::Declared { state: refused("state"), files: refused("files") }
}

/// The module loaded as publish starts it, with no host to reach, for `modules show <module folder>`, which asks
/// a folder's file what it states and has no more reason to give it the network than publish has.
pub fn unreaching_component(bytes: &[u8]) -> Result<ComponentModule, String> {
    ComponentModule::load_bytes(bytes, starting_loading(MANIFEST_CALL_LIMIT)).map_err(|e| escaped(&e.to_string()))
}

/// Why asking a module for its manifest failed. Both variants are already safe to print as they are:
/// every control character, line separator and bidirectional control in them is escaped. They differ in
/// who chose the words, and what the command may do with them.
/// - `ModuleSaid`: the module's own words (its error, or an answer that is not the protocol's), escaped
///   and cut at 120 characters by `installed::shown`. Quote it as what the module said.
/// - `Ours`: listen-fire's own sentence, with every value of the module's or the package's that it
///   embeds escaped, and never cut. Print it whole; passing it through `shown` again would cut the
///   advice at its end ("Upgrade listen-fire...").
#[derive(Debug, Clone, PartialEq)]
pub enum ManifestFault {
    ModuleSaid(String),
    Ours(String),
}

fn timed_out(limit: Duration) -> String {
    format!("the module did not answer its manifest call within {} seconds", limit.as_secs())
}

async fn within<T>(limit: Duration, future: impl std::future::Future<Output = T>) -> Result<T, ManifestFault> {
    tokio::time::timeout(limit, future).await.map_err(|_| ManifestFault::Ours(timed_out(limit)))
}

fn fault_of(error: RpcError) -> ManifestFault {
    match error {
        RpcError::Protocol { code, message, method: _, refusal: _ } => ManifestFault::ModuleSaid(shown(&format!("{code}: {message}"))),
        RpcError::Shape(text) => ManifestFault::ModuleSaid(shown(&text)),
        RpcError::Unreachable(_) | RpcError::Unanswered(_) | RpcError::Transport { .. } | RpcError::AnswerTooLarge { .. } => ManifestFault::Ours(escaped(&error.message())),
    }
}

fn standing_of(answer: &Js, module: &ModuleFolder) -> Result<(), ManifestFault> {
    let speaker = Speaker { name: &external_name_of(&module.name), slot: None, package: Package::in_dir(&module.folder) };
    protocol_standing(answer, &speaker).map_err(|text| ManifestFault::Ours(escaped(&text)))
}

/// The module's answer to `manifest`, once its protocol is one this listen-fire speaks. The call needs a tokio `LocalSet`.
/// When the call runs out of time it is let go, not stopped: the instance carries on as a task of the
/// `LocalSet` until the runtime is dropped, so a caller that is refused here must return at once and
/// let the process end, not await anything else on the same `LocalSet`.
pub async fn manifest_answer_of(starting: Starting<'_>) -> Result<Js, ManifestFault> {
    manifest_answer_within(starting, MANIFEST_CALL_LIMIT).await
}

async fn manifest_answer_within(starting: Starting<'_>, limit: Duration) -> Result<Js, ManifestFault> {
    let Starting { module, bytes } = starting;
    let component = ComponentModule::load_bytes(bytes, starting_loading(limit)).map_err(|e| ManifestFault::Ours(escaped(&e.to_string())))?;
    let external = external_name_of(&module.name);
    let call = Call { base_url: &external, bearer: None, team_id: LOCAL_TENANT, method: "manifest", cache_scope_id: "<none>", params: json!({}), auth: None, kit_label: None };
    let calling = call_component_carrying(&component, Module { name: &external, package: &module.name }, call, Carried::nothing_but(module_component::RequestLimits::Counted(std::sync::Arc::new(crate::request_gate::NoRequests))));
    let answered = within(limit, calling).await?;
    let answer = answered.answer.map_err(fault_of)?;
    standing_of(&answer, module)?;
    Ok(answer)
}

/// The module's credential declarations, held to the rules every host holds them to as it reads the
/// manifest: one every host would refuse is not published.
fn credentials_held(module: &ModuleFolder, answer: &Js) -> Result<(), String> {
    let methods: Vec<String> = answer.get("methods").and_then(Js::as_array).into_iter().flatten().filter_map(Js::as_str).map(str::to_string).collect();
    let hosts = crate::oauth2::PackageHosts { hosts: module.reaches.clone(), any_host: module.reaches_any_host.is_some(), address_field: module.address_field.clone() };
    let read = crate::externals::ManifestRead {
        module: &external_name_of(&module.name),
        package: &module.name,
        reaching: crate::oauth2::Reaching::Component(Some(hosts)),
        methods: &methods,
        auth_field: None,
        raw: answer,
    };
    crate::externals::declarations_held(read).map(drop)
}

/// `starting_loading`, for the contract of the role `slot`, lending no connection.
pub(crate) fn role_loading(slot: Slot, limit: Duration) -> Loading {
    Loading {
        contract: Contract::Role { export: slot.export() },
        connecting: Connecting::Refused(crate::kept_module::LENDS_NO_CONNECTIONS.to_owned()),
        ..starting_loading(limit)
    }
}

/// A module that fills a role, loaded for its role's contract and lent no connection, asked its manifest
/// as an installed one is asked (a slot request through its `handle`). Its answer is checked by
/// `Stated::of_role_answer`. Needs a tokio `LocalSet`, as `manifest_answer_of` does.
async fn role_manifest_answer_within(starting: Starting<'_>, slot: Slot, limit: Duration) -> Result<Js, ManifestFault> {
    role_manifest_answer_given(starting, slot, &crate::json::Obj::new(), limit).await
}

/// `role_manifest_answer_within` under settings: publish sends none, a test sends the ones that make a module reach for a connection.
async fn role_manifest_answer_given(starting: Starting<'_>, slot: Slot, settings: &crate::json::Obj, limit: Duration) -> Result<Js, ManifestFault> {
    let Starting { module, bytes } = starting;
    let component = ComponentModule::load_bytes(bytes, role_loading(slot, limit)).map_err(|e| ManifestFault::Ours(escaped(&e.to_string())))?;
    let asked = crate::slot_client::request_body("manifest", crate::json::Obj::new(), settings);
    let answer = within(limit, component.call_role(asked.as_bytes())).await?.map_err(|e| ManifestFault::Ours(escaped(&e.to_string())))?;
    crate::slot_client::answered(&module.written(), &answer).map_err(|error| match error.decided() {
        // listen-fire's own sentence, which quotes the module only through `shown`.
        crate::slot_client::Decided::Unreached | crate::slot_client::Decided::HostGaveUp | crate::slot_client::Decided::HostRefused | crate::slot_client::Decided::NotSent => ManifestFault::Ours(escaped(&error.message)),
        crate::slot_client::Decided::ByTheModule => ManifestFault::ModuleSaid(shown(&format!("{}: {}", error.code, error.message))),
    })
}

/// The most of a package.json that publish reads: the file is written by whoever opened the pull
/// request, so its size is theirs to choose.
const MOST_PACKAGE_BYTES: u64 = 1024 * 1024;

/// The person's own argument, and the advice after it names it, so it is escaped but never cut.
fn in_folder(folder: &Path) -> String {
    escaped(&folder.display().to_string())
}

fn unreadable(folder: &Path, why: &str) -> Refusal {
    refusal("PUBLISH_FOLDER_UNREADABLE", format!("{}/package.json cannot be read: {why}.", in_folder(folder)))
}

fn outside_the_folder(folder: &Path, component: &str) -> Refusal {
    refusal(
        "PUBLISH_NOT_A_COMPONENT",
        format!("{}/package.json gives lf.component \"{}\". lf.component must name a file inside the module's folder.", in_folder(folder), shown(component)),
    )
}

const A_LINK: &str = "it is a link, and listen-fire publishes only a real file";
const NOT_REGULAR: &str = "it is not a regular file";

/// Looks at a path without following it: through a link, a folder cloned from a stranger could make
/// publish read any file, and a pipe or a device would wait for a writer or never end.
fn regular_file_size(path: &Path) -> Result<Option<u64>, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(A_LINK.into()),
        Ok(meta) if !meta.is_file() => Err(NOT_REGULAR.into()),
        Ok(meta) => Ok(Some(meta.len())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(shown(&e.to_string())),
    }
}

pub(crate) fn read_package(folder: &Path) -> Result<Map<String, Value>, Refusal> {
    let path = folder.join("package.json");
    match regular_file_size(&path) {
        Ok(Some(size)) if size > MOST_PACKAGE_BYTES => return Err(unreadable(folder, "it is larger than 1 MiB, the most listen-fire reads of a package.json")),
        Ok(Some(_)) => {}
        Ok(None) => return Err(unreadable(folder, "it is not there")),
        Err(why) => return Err(unreadable(folder, &why)),
    }
    let text = std::fs::read_to_string(&path).map_err(|e| unreadable(folder, &shown(&e.to_string())))?;
    let raw: Value = serde_json::from_str(&text).map_err(|e| unreadable(folder, &format!("it is not JSON ({})", shown(&e.to_string()))))?;
    match raw {
        Value::Object(fields) => Ok(fields),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => Err(unreadable(folder, "it is not a JSON object")),
    }
}

/// The address the registry entry names as its source, which is public. Only a plain https address is
/// kept; one that holds a user name or password is refused, since publishing it would leak the secret.
fn source_url_of(folder: &Path, package: &Map<String, Value>) -> Result<Option<String>, Refusal> {
    let text = match package.get("repository") {
        Some(Value::String(url)) => url,
        Some(Value::Object(repository)) => match repository.get("url").and_then(Value::as_str) {
            Some(url) => url,
            None => return Ok(None),
        },
        None | Some(Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_)) => return Ok(None),
    };
    let Ok(url) = url::Url::parse(text) else { return Ok(None) };
    if url.scheme() != "https" || url.host_str().is_none() {
        return Ok(None);
    }
    if !url.username().is_empty() || url.password().is_some() {
        // Only the host is quoted: the rest of the address is where the secret is.
        return Err(refusal(
            "PUBLISH_REPOSITORY_INVALID",
            format!(
                "{}/package.json gives a repository address on {} that holds a user name or password. Publish would make it public. Remove it from repository.",
                in_folder(folder),
                shown(url.host_str().unwrap_or_default())
            ),
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Ok(None);
    }
    let address = url.as_str();
    Ok(Some(address.strip_suffix(".git").unwrap_or(address).to_string()))
}

/// Megabytes to a tenth, rounded, in whole number arithmetic.
fn megabytes(bytes: u64) -> String {
    let tenths = (u128::from(bytes) * 10 + 500_000) / 1_000_000;
    format!("{}.{}", tenths / 10, tenths % 10)
}

fn most_component_bytes() -> u64 {
    u64::try_from(MOST_COMPONENT_BYTES).unwrap_or(u64::MAX)
}

/// A module's folder as `modules publish` and `modules test` both read it first: its `package.json`, and the name its `lf.name` gives.
pub struct NamedFolder {
    pub package: Map<String, Value>,
    pub name: String,
    pub role: Option<Slot>,
}

pub fn read_named_folder(folder: &Path) -> Result<NamedFolder, Refusal> {
    let package = read_package(folder)?;
    let name = package.get("lf").and_then(Value::as_object).and_then(|lf| lf.get("name")).and_then(Value::as_str).ok_or_else(|| {
        refusal(
            "PUBLISH_NO_NAME",
            format!("{}/package.json has no lf.name. Add the name programs connect the module by, such as \"lf\": {{ \"name\": \"@lf/airtable\" }}.", in_folder(folder)),
        )
    })?;
    // lf.name is the plain name; a role is lf.role's.
    let parsed = ModuleName::parse(name).ok().filter(|parsed| parsed.role.is_none()).ok_or_else(|| crate::module_name::invalid(name))?;
    let role = match package.get("lf").and_then(Value::as_object).and_then(|lf| lf.get("role")) {
        None => None,
        Some(Value::String(word)) => Some(Slot::of(word).ok_or_else(|| {
            let roles: Vec<&str> = Slot::ALL.iter().map(|slot| slot.name()).collect();
            not_valid(name, &format!("lf.role is \"{}\", which is not a role ({})", shown(word), roles.join(", ")))
        })?),
        Some(_) => return Err(not_valid(name, "lf.role must be a role name")),
    };
    ModuleName { role, ..parsed }.installable()?;
    if let Some(retired) = crate::core::retired_module(name) {
        return Err(retired.refusal());
    }
    let name = name.to_string();
    Ok(NamedFolder { package, name, role })
}

/// The file `lf.component` names, once it is a built, regular file inside the module's folder.
pub fn component_file(folder: &Path, component: &str) -> Result<PathBuf, Refusal> {
    if Path::new(component).is_absolute() || component.split('/').any(|part| part.is_empty() || part == "..") {
        // The file is uploaded, so a value that leaves the folder would publish any file on this machine.
        return Err(outside_the_folder(folder, component));
    }
    let parts: Vec<&str> = component.split('/').collect();
    let mut walked = folder.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        walked.push(part);
        // A folder that is a link to elsewhere would put the file outside the module's folder after all.
        if std::fs::symlink_metadata(&walked).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(outside_the_folder(folder, component));
        }
    }
    let wasm = folder.join(component);
    let shown_path = format!("{}/{}", in_folder(folder), shown(component));
    let size = match regular_file_size(&wasm) {
        Ok(Some(size)) => size,
        Ok(None) => return Err(not_built(&shown_path)),
        Err(why) => return Err(cannot_publish(&shown_path, &why)),
    };
    if size > most_component_bytes() {
        return Err(too_large(&shown_path, size));
    }
    Ok(wasm)
}

pub fn read_module_folder(folder: &Path) -> Result<ModuleFolder, Refusal> {
    let NamedFolder { package, name, role } = read_named_folder(folder)?;
    let name = name.as_str();
    let lf = package.get("lf").and_then(Value::as_object);
    let lf_text = |key: &str| lf.and_then(|lf| lf.get(key)).and_then(Value::as_str);
    let invalid_version = |given: Option<&str>| {
        let gives = given.map_or_else(|| "gives no version".to_string(), |v| format!("gives version \"{}\"", shown(v)));
        refusal(
            "PUBLISH_VERSION_INVALID",
            format!("{}/package.json {gives}, which cannot be a registry tag that listen-fire add reads. Give a version such as 0.14.0, with nothing after \"+\".", in_folder(folder)),
        )
    };
    let given = match package.get("version") {
        None => None,
        Some(Value::String(v)) => Some(v.as_str()),
        Some(other) => return Err(invalid_version(Some(&other.to_string()))),
    };
    let version = given
        .ok_or_else(|| invalid_version(None))
        .and_then(|v| semver::Version::parse(v).ok().filter(|parsed| parsed.build.is_empty() && is_tag(&parsed.to_string())).ok_or_else(|| invalid_version(Some(v))))?;
    let component = lf_text("component").ok_or_else(|| {
        refusal("PUBLISH_NOT_A_COMPONENT", format!("{}/package.json names no lf.component. This listen-fire publishes WebAssembly modules only.", in_folder(folder)))
    })?;
    let wasm = component_file(folder, component)?;
    let reaches = match lf.and_then(|lf| lf.get("reaches")) {
        None => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| not_valid(name, "lf.reaches must list host names"))?,
        Some(_) => return Err(not_valid(name, "lf.reaches must be a list of host names")),
    };
    let reaches_any_host = lf
        .and_then(|lf| lf.get("reachesAnyHost"))
        .map(|value| crate::installed::reaches_any_host_sentence(value.as_str()))
        .transpose()
        .map_err(|why| not_valid(name, &why))?;
    let address_field = lf.and_then(|lf| lf.get("addressField")).map(|value| crate::installed::address_field_name(value.as_str())).transpose().map_err(|why| not_valid(name, &why))?;
    let capabilities = declared_capabilities(name, lf)?;
    Ok(ModuleFolder { folder: folder.to_path_buf(), name: name.to_string(), role, version, wasm, reaches, reaches_any_host, address_field, capabilities, source_url: source_url_of(folder, &package)? })
}

/// The capabilities a package's `lf` object declares.
pub fn declared_capabilities(name: &str, lf: Option<&Map<String, Value>>) -> Result<Vec<Capability>, Refusal> {
    match lf.and_then(|lf| lf.get("capabilities")) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let names = items.iter().map(Value::as_str).collect::<Option<Vec<_>>>().ok_or_else(|| not_valid(name, "lf.capabilities must be a list of names"))?;
            declared_names(names).map_err(|why| not_valid(name, &why))
        }
        Some(_) => Err(not_valid(name, "lf.capabilities must be a list of names")),
    }
}

fn not_built(shown_path: &str) -> Refusal {
    refusal("PUBLISH_NOT_BUILT", format!("{shown_path} is not built. Build the module first, with lf-build-component from the module kit."))
}

fn cannot_publish(shown_path: &str, why: &str) -> Refusal {
    refusal("PUBLISH_NOT_BUILT", format!("{shown_path} cannot be published: {why}."))
}

fn too_large(shown_path: &str, size: u64) -> Refusal {
    refusal("PUBLISH_TOO_LARGE", format!("{shown_path} is {} MB. listen-fire add takes a module file of at most {} MB.", megabytes(size), megabytes(most_component_bytes())))
}

/// The module file's path as a message names it, as `read_module_folder` named it.
fn file_shown(module: &ModuleFolder) -> String {
    shown_in(&ComponentAt { folder: &module.folder, wasm: &module.wasm })
}

fn shown_in(at: &ComponentAt<'_>) -> String {
    let component = at.wasm.strip_prefix(at.folder).unwrap_or(at.wasm);
    format!("{}/{}", in_folder(at.folder), shown(&component.display().to_string()))
}

/// A module file and the folder whose `lf.component` names it.
pub struct ComponentAt<'a> {
    pub folder: &'a Path,
    pub wasm: &'a Path,
}

/// The module file, read once: these bytes are what starts, what is hashed and what is uploaded.
/// The file was looked at when the folder was read, but what is at its path now may have changed
/// since: it is opened without following a link there (nor waiting on a pipe), its size is taken
/// from the open file, and no more than the limit and one byte is read, however much it has grown.
fn read_module_file(module: &ModuleFolder) -> Result<Vec<u8>, Refusal> {
    read_component_file(&ComponentAt { folder: &module.folder, wasm: &module.wasm })
}

pub fn read_component_file(at: &ComponentAt<'_>) -> Result<Vec<u8>, Refusal> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let shown_path = shown_in(at);
    let opened = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(at.wasm);
    let file = match opened {
        Ok(file) => file,
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(cannot_publish(&shown_path, A_LINK)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(not_built(&shown_path)),
        Err(e) => return Err(cannot_publish(&shown_path, &shown(&e.to_string()))),
    };
    let meta = file.metadata().map_err(|e| cannot_publish(&shown_path, &shown(&e.to_string())))?;
    if !meta.is_file() {
        return Err(cannot_publish(&shown_path, NOT_REGULAR));
    }
    if meta.len() > most_component_bytes() {
        return Err(too_large(&shown_path, meta.len()));
    }
    let mut bytes = Vec::new();
    file.take(most_component_bytes() + 1).read_to_end(&mut bytes).map_err(|e| cannot_publish(&shown_path, &shown(&e.to_string())))?;
    let read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if read > most_component_bytes() {
        return Err(too_large(&shown_path, read));
    }
    Ok(bytes)
}

fn not_valid(name: &str, why: &str) -> Refusal {
    refusal("PUBLISH_MANIFEST_INVALID", format!("the manifest for {} would not be valid: {why}.", shown(name)))
}

pub struct ManifestParts<'a> {
    pub module: &'a ModuleFolder,
    pub stated: &'a Stated,
}

/// The module manifest as JSON text, keys sorted and no spaces (this crate's serde_json keeps objects
/// sorted), so the same parts always give the same bytes. It is parsed as `add` parses it.
pub fn manifest_text(parts: ManifestParts<'_>) -> Result<String, Refusal> {
    let ManifestParts { module, stated } = parts;
    let mut manifest = json!({
        "name": module.name,
        "protocol": stated.protocol,
        "protocolMinor": stated.protocol_minor,
        "reaches": module.reaches,
        "runs": "component",
        "version": module.version.to_string(),
    });
    if !module.capabilities.is_empty() {
        manifest["capabilities"] = json!(module.capabilities.iter().map(|capability| capability.name()).collect::<Vec<_>>());
    }
    if let Some(role) = module.role {
        manifest["role"] = json!(role.name());
    }
    if let Some(why) = &module.reaches_any_host {
        manifest["reachesAnyHost"] = json!(why);
    }
    if let Some(field) = &module.address_field {
        manifest["addressField"] = json!(field);
    }
    ModuleManifest::parse(&manifest).map_err(|why| not_valid(&module.name, &why))?;
    Ok(manifest.to_string())
}

pub struct EntryParts<'a> {
    pub manifest_text: &'a str,
    pub wasm: &'a [u8],
    pub source_url: Option<&'a str>,
}

/// The bytes a push sends and the digests it names them by.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltEntry {
    pub config: Vec<u8>,
    pub config_digest: String,
    pub image_manifest: Vec<u8>,
    /// The image manifest's digest, which `add` records as the entry's own.
    pub digest: String,
    /// The file's digest.
    pub checksum: String,
}

/// No time stamp goes in, so the same parts give the same bytes.
pub fn build_entry(parts: EntryParts<'_>) -> BuiltEntry {
    let checksum = sha256_of(parts.wasm);
    let config = json!({ "architecture": "wasm", "layerDigests": [checksum], "os": "wasip2" }).to_string().into_bytes();
    let config_digest = sha256_of(&config);
    let mut annotations = Map::new();
    annotations.insert(MODULE_ANNOTATION.to_string(), Value::String(parts.manifest_text.to_string()));
    if let Some(source) = parts.source_url {
        annotations.insert("org.opencontainers.image.source".to_string(), Value::String(source.to_string()));
    }
    let image_manifest = json!({
        "annotations": annotations,
        "config": { "digest": config_digest, "mediaType": WASM_CONFIG, "size": config.len() },
        "layers": [{ "digest": checksum, "mediaType": WASM_FILE, "size": parts.wasm.len() }],
        "mediaType": IMAGE_MANIFEST,
        "schemaVersion": 2,
    })
    .to_string()
    .into_bytes();
    let digest = sha256_of(&image_manifest);
    BuiltEntry { config, config_digest, image_manifest, digest, checksum }
}

/// What decides where a module goes: its name and the `--to` given.
struct Destination<'a> {
    name: &'a str,
    /// Only to name in the advice of a refusal.
    folder: &'a Path,
    to: Option<&'a str>,
}

/// Every module goes where `--to` says: no name is mapped to an address.
fn destination(of: Destination<'_>) -> Result<Address, Refusal> {
    let Destination { name, folder, to } = of;
    let to = to.ok_or_else(|| {
        refusal(
            "PUBLISH_ADDRESS_NEEDED",
            format!("{} needs an address to be published to. Say where: listen-fire modules publish {} --to <registry>/<path>", shown(name), in_folder(folder)),
        )
    })?;
    Address::parse(to).map_err(|message| refusal("REGISTRY_ADDRESS_INVALID", message))
}

/// `listen-fire modules publish`, as the command line asked for it.
pub struct Publishing<'a> {
    pub folder: &'a Path,
    pub to: Option<&'a str>,
    pub dry_run: bool,
    /// One JSON document on `out` in place of the lines, a refusal included.
    pub json: bool,
    pub out: &'a mut dyn Write,
}

fn line(out: &mut dyn Write, text: &str) -> Result<(), String> {
    writeln!(out, "{text}").map_err(|e| e.to_string())
}

/// A module nothing refused before the first request: what is sent, and where.
struct Ready {
    module: ModuleFolder,
    at: Address,
    wasm: Vec<u8>,
    stated: Stated,
    built: BuiltEntry,
}

async fn ready(folder: &Path, to: Option<&str>) -> Result<Ready, Refusal> {
    let module = read_module_folder(folder)?;
    let at = destination(Destination { name: &module.name, folder, to })?;
    let wasm = read_module_file(&module)?;
    let written = module.written();
    crate::role_contract::component_agrees(&wasm, crate::role_contract::Declaring { written: &written, role: module.role, declared: &module.capabilities })?;
    let file = file_shown(&module);
    let not_started = |why: &str| refusal("PUBLISH_COMPONENT_REFUSED", format!("{file} did not start, so it was not published: {}.", why.strip_suffix('.').unwrap_or(why)));
    let starting = Starting { module: &module, bytes: &wasm };
    // Returned at once: a module that ran out of time is still running, until the process ends.
    let started = |fault| match fault {
        ManifestFault::ModuleSaid(text) | ManifestFault::Ours(text) => not_started(&text),
    };
    let stated = match module.role {
        None => {
            let answer = manifest_answer_of(starting).await.map_err(started)?;
            let stated = Stated::of_answer(&answer).map_err(|refused| not_started(&refused.message))?;
            credentials_held(&module, &answer).map_err(|refused| not_started(&refused))?;
            name_agrees(&module, &stated)?;
            stated
        }
        Some(slot) if crate::role_contract::runs(slot).is_some() => {
            let answer = role_manifest_answer_within(starting, slot, MANIFEST_CALL_LIMIT).await.map_err(started)?;
            Stated::of_role_answer(&answer, crate::slot_client::RoleAnswer { written: &written, name: &module.name, slot })?
        }
        Some(_) => return Err(role_not_supported(&ModuleName::parse(&written)?, Doing::Publish)),
    };
    let manifest = manifest_text(ManifestParts { module: &module, stated: &stated })?;
    let built = build_entry(EntryParts { manifest_text: &manifest, wasm: &wasm, source_url: module.source_url.as_deref() });
    Ok(Ready { module, at, wasm, stated, built })
}

impl Ready {
    fn size(&self) -> u64 {
        u64::try_from(self.wasm.len()).unwrap_or(u64::MAX)
    }

    /// What will be sent, before anything is.
    fn preview(&self, out: &mut dyn Write) -> Result<(), String> {
        let reaches = crate::installed::request_lines(crate::installed::Reaching { hosts: &self.module.reaches, any_host: self.module.reaches_any_host.as_deref() });
        line(out, &format!("{} {}, to {}", self.module.name, self.module.version, self.at))?;
        if let Some(role) = self.module.role {
            line(out, &format!("It fills the {} role.", role.name()))?;
        }
        line(out, &format!("It runs inside listen-fire as a WebAssembly module. It needs adapter protocol {}.{}.", self.stated.protocol, self.stated.protocol_minor))?;
        for reach in &reaches {
            line(out, reach)?;
        }
        if self.module.capabilities.contains(&Capability::Connect) {
            line(out, "It may open connections, only to addresses its operator gives in its settings.")?;
        }
        line(out, &format!("Its file is {} MB, checksum sha256:{}.", megabytes(self.size()), short(&self.built.checksum)))
    }

    async fn send(&self, folder: &Path) -> Result<(), Refusal> {
        let at = &self.at;
        let version = self.module.version.to_string();
        let variable = token_variable(&at.registry);
        if std::env::var(&variable).map_or(true, |token| token.is_empty()) {
            return Err(refusal("PUBLISH_NO_TOKEN", format!("{variable} is not set. Publishing to {} needs a token that can write there, in {variable}.", at.registry)));
        }
        let exists = || {
            refusal(
                "PUBLISH_VERSION_EXISTS",
                format!("{at} already has {version}. Publish does not replace a version it finds there. Raise the version in {}/package.json and publish again.", in_folder(folder)),
            )
        };
        let mut client = Client::new();
        // Asked again before the tag is put; this early answer only spares the uploads for a version already there.
        if client.has_tag(Reference { at, reference: &version }).await? {
            return Err(exists());
        }
        // The tag is put last: until it is, the registry has no version a reader could find half made.
        client.upload(Blob { at, digest: &self.built.config_digest, bytes: &self.built.config }).await?;
        client.upload(Blob { at, digest: &self.built.checksum, bytes: &self.wasm }).await?;
        match client.put_new_manifest(Tagged { at, tag: &version, image_manifest: &self.built.image_manifest }).await? {
            ManifestPut::Put => Ok(()),
            ManifestPut::VersionExists => Err(exists()),
        }
    }

    fn tell_published(&self, out: &mut dyn Write) -> Result<(), String> {
        let (name, version, at) = (&self.module.name, &self.module.version, &self.at);
        line(out, &format!("published {name} {version} to {at}"))?;
        line(out, &format!("checksum {}", self.built.checksum))?;
        line(out, "To list this release, add the next line to \"versions\" in the module's entry in the modules list. It is the checksum of the release, which covers the module's file and its manifest.")?;
        line(out, &format!("\"{version}\": \"{}\"", self.built.digest))?;
        line(out, &format!("next: listen-fire add {at}@{version}"))
    }

    fn to_json(&self, published: bool) -> Js {
        Js::Obj(crate::obj! {
            "module" => Js::str(&self.module.name),
            "version" => Js::str(self.module.version.to_string()),
            "address" => Js::str(self.at.to_string()),
            "checksum" => Js::str(&self.built.checksum),
            "digest" => Js::str(&self.built.digest),
            "size" => Js::Num(self.size().into()),
            "reaches" => Js::strings(&self.module.reaches),
            "reachesAnyHost" => self.module.reaches_any_host.as_deref().map_or(Js::Null, Js::str),
            "protocol" => Js::Num(self.stated.protocol.into()),
            "protocolMinor" => Js::Num(self.stated.protocol_minor.into()),
            "published" => Js::Bool(published),
        })
    }
}

/// A refusal as `--json` gives it: the message, and its code apart from it.
fn refusal_json(refused: &Refusal) -> Js {
    Js::Obj(crate::obj! { "error" => Js::str(&refused.message), "code" => Js::str(refused.code) })
}

/// Everything that can refuse the module is done before the first request, so nothing is sent for a
/// module that will be refused; the token is read only once there is something to send.
pub async fn publish(publishing: Publishing<'_>) -> Result<i32, String> {
    let Publishing { folder, to, dry_run, json, mut out } = publishing;
    let refused = |mut out: &mut dyn Write, refused: Refusal| if json { crate::lfjson::emit(&mut out, &refusal_json(&refused), 1) } else { Err(refused.into()) };
    let ready = match ready(folder, to).await {
        Ok(ready) => ready,
        Err(refusal) => return refused(out, refusal),
    };
    if !json {
        ready.preview(out)?;
    }
    if dry_run {
        return if json { crate::lfjson::emit(&mut out, &ready.to_json(false), 0) } else { line(out, "Nothing was published (--dry-run).").map(|()| 0) };
    }
    if let Err(refusal) = ready.send(folder).await {
        return refused(out, refusal);
    }
    if json {
        return crate::lfjson::emit(&mut out, &ready.to_json(true), 0);
    }
    ready.tell_published(out)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http_out::hex;
    use crate::registry::Entry;
    use sha2::{Digest, Sha256};

    fn airtable() -> ModuleFolder {
        ModuleFolder { folder: "m".into(), name: "@lf/airtable".into(), role: None, version: semver::Version::parse("0.14.0").unwrap(), wasm: "m/dist/airtable.wasm".into(), reaches: vec!["api.airtable.com".into()], reaches_any_host: None, address_field: None, capabilities: vec![], source_url: None }
    }
    fn stated() -> Stated { Stated { protocol: 2, protocol_minor: 6, named: Named::AdapterType("airtable".into()) } }

    /// A temporary folder that is removed when the test ends.
    struct Folder(PathBuf);
    impl std::ops::Deref for Folder {
        type Target = PathBuf;
        fn deref(&self) -> &PathBuf { &self.0 }
    }
    impl Drop for Folder {
        fn drop(&mut self) { std::fs::remove_dir_all(&self.0).ok(); }
    }

    /// A fresh folder holding `package` as its package.json (none when None) and, when `file` is given, `dist/m.wasm` of that many bytes (sparse).
    struct Made<'a> { package: Option<&'a str>, file: Option<u64> }
    fn made(made: Made<'_>) -> Folder {
        let dir = Folder(std::env::temp_dir().join(format!("lf-publish-{}", uuid::Uuid::new_v4())));
        std::fs::create_dir_all(dir.join("dist")).unwrap();
        if let Some(package) = made.package { std::fs::write(dir.join("package.json"), package).unwrap(); }
        if let Some(len) = made.file { std::fs::File::create(dir.join("dist/m.wasm")).unwrap().set_len(len).unwrap(); }
        dir
    }

    #[test]
    fn what_a_module_states_is_read_from_its_manifest_answer() {
        let answer = Js::parse(br#"{"protocolVersion":2,"protocolMinor":6,"adapterType":"airtable","methods":[]}"#).unwrap();
        let stated = Stated::of_answer(&answer).unwrap();
        assert_eq!((stated.protocol, stated.protocol_minor, stated.named), (2, 6, Named::AdapterType("airtable".into())));
    }

    #[test]
    fn an_absent_minor_reads_as_0() {
        let answer = Js::parse(br#"{"protocolVersion":2,"adapterType":"airtable","methods":[]}"#).unwrap();
        assert_eq!(Stated::of_answer(&answer).unwrap().protocol_minor, 0);
    }

    #[test]
    fn a_module_that_names_no_adapter_type_is_refused() {
        let answer = Js::parse(br#"{"protocolVersion":2,"methods":[]}"#).unwrap();
        let refusal = Stated::of_answer(&answer).unwrap_err();
        assert_eq!(refusal.code, "PUBLISH_COMPONENT_REFUSED");
        assert!(refusal.message.contains("its manifest names no adapterType"), "{}", refusal.message);
    }

    #[test]
    fn a_module_that_names_no_protocol_is_refused() {
        let answer = Js::parse(br#"{"adapterType":"airtable","methods":[]}"#).unwrap();
        let refusal = Stated::of_answer(&answer).unwrap_err();
        assert_eq!(refusal.code, "PUBLISH_COMPONENT_REFUSED");
        assert!(refusal.message.contains("its manifest names no protocolVersion"), "{}", refusal.message);
    }

    #[test]
    fn a_protocol_version_that_is_not_a_whole_number_says_so() {
        for given in [r#""2""#, "2.5", "-1", "2.0", "null", "[2]"] {
            let answer = Js::parse(format!(r#"{{"protocolVersion":{given},"adapterType":"airtable"}}"#).as_bytes()).unwrap();
            let refusal = Stated::of_answer(&answer).unwrap_err();
            assert_eq!(refusal.code, "PUBLISH_COMPONENT_REFUSED", "{given}");
            assert_eq!(refusal.message, "its manifest's protocolVersion is not a whole number", "{given}");
        }
    }

    #[test]
    fn a_protocol_minor_that_is_not_a_whole_number_is_refused_here() {
        for given in [r#""6""#, "0.5", "-1", "null", "true"] {
            let answer = Js::parse(format!(r#"{{"protocolVersion":2,"protocolMinor":{given},"adapterType":"airtable"}}"#).as_bytes()).unwrap();
            let refusal = Stated::of_answer(&answer).unwrap_err();
            assert_eq!(refusal.code, "PUBLISH_COMPONENT_REFUSED", "{given}");
            assert_eq!(refusal.message, "its manifest's protocolMinor is not a whole number", "{given}");
        }
    }

    #[test]
    fn an_adapter_type_that_is_not_text_says_so() {
        for given in ["7", "null", "true", r#"["pipedrive"]"#, r#"{"name":"pipedrive"}"#] {
            let answer = Js::parse(format!(r#"{{"protocolVersion":2,"adapterType":{given}}}"#).as_bytes()).unwrap();
            let refusal = Stated::of_answer(&answer).unwrap_err();
            assert_eq!(refusal.code, "PUBLISH_COMPONENT_REFUSED", "{given}");
            assert_eq!(refusal.message, "its manifest's adapterType is not text", "{given}");
        }
    }

    #[test]
    fn the_package_s_name_must_be_the_module_s_own() {
        let refusal = name_agrees(&ModuleFolder { name: "@lf/airtable2".into(), ..airtable() }, &stated()).unwrap_err();
        assert_eq!(refusal.code, "PUBLISH_NAME_DISAGREES");
        assert_eq!(refusal.message, "m/package.json names the module @lf/airtable2, so programs connect it as \"airtable2\", but the module calls itself \"airtable\". Make the two agree.");
        assert!(name_agrees(&airtable(), &stated()).is_ok());
    }

    #[test]
    fn the_module_is_started_with_no_host_to_reach() {
        let loading = starting_loading(MANIFEST_CALL_LIMIT);
        assert!(loading.reaches.declared.is_empty() && loading.reaches.origins.is_empty() && loading.reaches.address_field.is_none());
    }

    #[test]
    fn the_manifest_call_has_30_seconds_and_the_component_s_own_deadline_comes_after() {
        assert_eq!(MANIFEST_CALL_LIMIT, Duration::from_secs(30));
        assert!(starting_loading(MANIFEST_CALL_LIMIT).call_deadline > MANIFEST_CALL_LIMIT);
        assert_eq!(timed_out(MANIFEST_CALL_LIMIT), "the module did not answer its manifest call within 30 seconds");
    }

    fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, future)
    }

    #[test]
    fn a_call_that_does_not_answer_in_time_is_refused_in_listen_fire_s_words() {
        let fault = block_on(within(Duration::from_millis(20), std::future::pending::<()>())).unwrap_err();
        assert_eq!(fault, ManifestFault::Ours("the module did not answer its manifest call within 0 seconds".into()));
        let ManifestFault::Ours(text) = fault else { panic!("not listen-fire's words") };
        assert!(!text.contains("callTimeout"), "{text}");
        assert_eq!(block_on(within(Duration::from_secs(5), async { 7 })), Ok(7));
    }

    #[test]
    fn what_a_module_says_in_its_error_is_escaped_and_cut() {
        let said = |message: &str| fault_of(RpcError::Protocol { code: "BOOM".into(), message: message.into(), method: "manifest".into(), refusal: None });
        let ManifestFault::ModuleSaid(escaped_text) = said("\u{1b}[31mred") else { panic!("not the module's words") };
        assert!(!escaped_text.contains('\u{1b}'), "{escaped_text:?}");
        assert!(escaped_text.contains("BOOM") && escaped_text.contains("red"), "{escaped_text:?}");
        let ManifestFault::ModuleSaid(long) = said(&"x".repeat(500)) else { panic!("not the module's words") };
        assert!(long.chars().count() <= 121, "{} characters", long.chars().count());
        let ManifestFault::ModuleSaid(shape) = fault_of(RpcError::Shape("answered with \u{1b}[31m".into())) else { panic!("not the module's words") };
        assert!(!shape.contains('\u{1b}'), "{shape:?}");
    }

    #[test]
    fn a_standing_refusal_embeds_the_package_and_the_protocol_escaped_and_ends_whole() {
        let name = format!("@lf/x\\u001b[31m{}", "n".repeat(300));
        let dir = made(Made { package: Some(&format!(r#"{{"name":"{name}","version":"1.0.0\u202e"}}"#)), file: None });
        let module = ModuleFolder { folder: dir.to_path_buf(), ..airtable() };
        let newer = Js::parse(br#"{"protocolVersion":3,"adapterType":"airtable"}"#).unwrap();
        let ManifestFault::Ours(text) = standing_of(&newer, &module).unwrap_err() else { panic!("not listen-fire's words") };
        assert!(!text.contains('\u{1b}') && !text.contains('\u{202e}'), "{text:?}");
        assert!(text.ends_with("Upgrade listen-fire."), "{text:?}");
        assert!(text.contains(&"n".repeat(300)), "the package name was cut: {text:?}");
        let older = Js::parse("{\"protocolVersion\":\"\\u001b[31m1\",\"adapterType\":\"airtable\"}".as_bytes()).unwrap();
        let ManifestFault::Ours(text) = standing_of(&older, &module).unwrap_err() else { panic!("not listen-fire's words") };
        assert!(!text.contains('\u{1b}'), "{text:?}");
        assert!(text.ends_with("update it to protocol version 2."), "{text:?}");
    }

    /// The module the repository keeps for its own tests, as a folder publish could read.
    fn pipedrive() -> (ModuleFolder, Vec<u8>) {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-modules/pipedrive");
        let wasm = folder.join("dist/pipedrive.wasm");
        let bytes = std::fs::read(&wasm).unwrap_or_else(|e| {
            panic!("{} is not built ({e}). Build it: cd test-modules/pipedrive && corepack pnpm build:component", wasm.display())
        });
        let module = ModuleFolder { folder, name: "@lf/pipedrive".into(), role: None, version: semver::Version::new(0, 14, 0), wasm, reaches: vec!["api.pipedrive.com".into()], reaches_any_host: None, address_field: None, capabilities: vec![], source_url: None };
        (module, bytes)
    }

    #[test]
    fn a_built_module_answers_its_manifest_and_states_its_protocol() {
        let (module, bytes) = pipedrive();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let answer = tokio::task::LocalSet::new().block_on(&runtime, manifest_answer_of(Starting { module: &module, bytes: &bytes })).unwrap();
        let stated = Stated::of_answer(&answer).unwrap();
        assert_eq!((stated.protocol, stated.named.clone()), (2, Named::AdapterType("pipedrive".into())));
        assert!(name_agrees(&module, &stated).is_ok());
    }

    /// The role probe (crates/module-component/tests/fixture/role-probe), a limiter named @acme/probe, as a folder publish could read.
    fn probe() -> (ModuleFolder, Vec<u8>) {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/role-probe");
        let wasm = folder.join("role-probe.wasm");
        let bytes = std::fs::read(&wasm).unwrap_or_else(|e| panic!("{} is not built (node crates/module-component/tests/fixture/role-probe/build.mjs): {e}", wasm.display()));
        let module = ModuleFolder {
            folder,
            name: "@acme/probe".into(),
            role: Some(Slot::Limiter),
            version: semver::Version::new(1, 0, 0),
            wasm,
            reaches: vec![],
            reaches_any_host: None,
            address_field: None,
            capabilities: vec![Capability::Connect],
            source_url: None,
        };
        (module, bytes)
    }

    fn with(answer: &Js, key: &str, value: &str) -> Js {
        let mut edited: Value = serde_json::from_str(&answer.to_json()).unwrap();
        edited[key] = Value::String(value.into());
        Js::parse(edited.to_string().as_bytes()).unwrap()
    }

    #[test]
    fn a_role_module_states_its_protocol_once_its_answer_names_the_packages_role_and_name() {
        let (module, bytes) = probe();
        let answer = block_on(role_manifest_answer_within(Starting { module: &module, bytes: &bytes }, Slot::Limiter, MANIFEST_CALL_LIMIT)).unwrap();
        let written = module.written();
        let role = crate::slot_client::RoleAnswer { written: &written, name: &module.name, slot: Slot::Limiter };
        let stated = Stated::of_role_answer(&answer, role).unwrap();
        assert_eq!((stated.protocol, stated.protocol_minor, stated.named.clone()), (2, 0, Named::RoleAndName));
        assert!(name_agrees(&module, &stated).is_ok());

        let models = Stated::of_role_answer(&with(&answer, "slot", "models"), role).unwrap_err();
        assert_eq!(models.code, "PUBLISH_COMPONENT_REFUSED");
        assert_eq!(models.message, "limiter=@acme/probe's manifest names the slot models, not limiter");
        let other = Stated::of_role_answer(&with(&answer, "name", "@acme/other"), role).unwrap_err();
        assert_eq!(other.code, "PUBLISH_COMPONENT_REFUSED");
        assert_eq!(other.message, "limiter=@acme/probe's manifest names the module @acme/other, not @acme/probe");
    }

    #[test]
    fn a_role_modules_manifest_read_lends_it_no_connection() {
        let (module, bytes) = probe();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let at = listener.local_addr().unwrap();
        // The probe connects while its manifest is read when its settings say so; the read publish makes is lent none.
        let settings: crate::json::Obj = [("manifest_connects".to_string(), Js::str(&at.to_string()))].into_iter().collect();
        let fault = block_on(role_manifest_answer_given(Starting { module: &module, bytes: &bytes }, Slot::Limiter, &settings, MANIFEST_CALL_LIMIT)).unwrap_err();
        let text = match fault {
            ManifestFault::Ours(text) | ManifestFault::ModuleSaid(text) => text,
        };
        assert!(text.contains("this command lends no connections"), "{text}");
        let seen = listener.accept().map(|_| ()).unwrap_err();
        assert_eq!(seen.kind(), std::io::ErrorKind::WouldBlock, "the listener saw a connection");
    }

    /// The clock starts paused, so a limit of zero has run out the moment its timer is set; the
    /// instance answers from a task of its own, which cannot run before the call first waits. So the
    /// call is refused exactly when the limit is applied to it, however quickly the module answers.
    #[test]
    fn the_manifest_call_is_held_to_its_limit() {
        let (module, bytes) = pipedrive();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
        let fault = tokio::task::LocalSet::new().block_on(&runtime, manifest_answer_within(Starting { module: &module, bytes: &bytes }, Duration::ZERO)).unwrap_err();
        assert_eq!(fault, ManifestFault::Ours(timed_out(Duration::ZERO)));
    }

    #[test]
    fn bytes_that_are_not_a_component_fail_to_start_with_the_loader_s_words() {
        let (module, _) = pipedrive();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let fault = tokio::task::LocalSet::new().block_on(&runtime, manifest_answer_of(Starting { module: &module, bytes: b"not wasm" })).unwrap_err();
        let ManifestFault::Ours(text) = fault else { panic!("not listen-fire's words: {fault:?}") };
        assert!(text.contains("compiling the component"), "{text}");
    }

    #[test]
    fn the_manifest_text_is_sorted_and_has_no_spaces() {
        assert_eq!(
            manifest_text(ManifestParts { module: &airtable(), stated: &stated() }).unwrap(),
            r#"{"name":"@lf/airtable","protocol":2,"protocolMinor":6,"reaches":["api.airtable.com"],"runs":"component","version":"0.14.0"}"#
        );
    }

    #[test]
    fn a_module_that_fills_a_role_publishes_the_role_in_its_manifest() {
        let module = ModuleFolder { name: "@lf/postgres".into(), role: Some(Slot::Limiter), ..airtable() };
        assert_eq!(
            manifest_text(ManifestParts { module: &module, stated: &stated() }).unwrap(),
            r#"{"name":"@lf/postgres","protocol":2,"protocolMinor":6,"reaches":["api.airtable.com"],"role":"limiter","runs":"component","version":"0.14.0"}"#
        );
        assert_eq!(module.written(), "limiter=@lf/postgres");
    }

    #[test]
    fn a_package_that_names_a_role_is_read_and_one_that_names_a_word_that_is_none_is_refused() {
        let package = |lf: &str| format!(r#"{{"version":"0.14.0","lf":{{{lf},"component":"dist/m.wasm"}}}}"#);
        let read = read_module_folder(&made(Made { package: Some(&package(r#""name":"@lf/postgres","role":"limiter""#)), file: Some(8) })).unwrap();
        assert_eq!((read.name.as_str(), read.role), ("@lf/postgres", Some(Slot::Limiter)));
        let vision = read_module_folder(&made(Made { package: Some(&package(r#""name":"@lf/postgres","role":"vision""#)), file: Some(8) })).unwrap_err();
        assert_eq!(vision.code, "PUBLISH_MANIFEST_INVALID");
        assert!(vision.message.contains("lf.role is \"vision\", which is not a role (models, judge"), "{}", vision.message);
        let number = read_module_folder(&made(Made { package: Some(&package(r#""name":"@lf/postgres","role":3"#)), file: Some(8) })).unwrap_err();
        assert_eq!(number.code, "PUBLISH_MANIFEST_INVALID");
    }

    #[test]
    fn a_package_named_under_builtin_or_in_the_written_role_form_is_refused() {
        let package = |name: &str| format!(r#"{{"version":"0.14.0","lf":{{"name":"{name}","component":"dist/m.wasm"}}}}"#);
        let reserved = read_module_folder(&made(Made { package: Some(&package("@builtin/x")), file: Some(8) })).unwrap_err();
        assert_eq!(reserved.code, "MODULE_NAME_RESERVED");
        assert_eq!(reserved.message, "@builtin/x is under @builtin/, which is kept for the parts built into listen-fire. A module that is published, added or installed takes another scope.");
        let written = read_module_folder(&made(Made { package: Some(&package("limiter=@lf/postgres")), file: Some(8) })).unwrap_err();
        assert_eq!(written.code, "MODULE_NAME_INVALID");
    }

    #[test]
    fn a_package_named_as_a_retired_module_is_refused_with_its_replacement() {
        let package = r#"{"version":"0.18.0","lf":{"name":"@lf/system","component":"dist/m.wasm"}}"#;
        let retired = read_module_folder(&made(Made { package: Some(package), file: Some(8) })).unwrap_err();
        assert_eq!(retired.to_string(), crate::core::retired_module("@lf/system").unwrap().refusal().to_string());
    }

    #[test]
    fn a_module_that_keeps_state_publishes_the_capability_in_its_manifest() {
        let module = ModuleFolder { capabilities: vec![Capability::State], ..airtable() };
        let text = manifest_text(ManifestParts { module: &module, stated: &stated() }).unwrap();
        assert_eq!(
            text,
            r#"{"capabilities":["state"],"name":"@lf/airtable","protocol":2,"protocolMinor":6,"reaches":["api.airtable.com"],"runs":"component","version":"0.14.0"}"#
        );
    }

    #[test]
    fn the_entry_publish_builds_is_the_entry_add_reads() {
        let text = manifest_text(ManifestParts { module: &airtable(), stated: &stated() }).unwrap();
        let wasm = b"\0asm a few bytes".to_vec();
        let built = build_entry(EntryParts { manifest_text: &text, wasm: &wasm, source_url: Some("https://github.com/listen-fire/modules") });
        let entry = Entry::of_image_manifest(&built.image_manifest).unwrap();
        assert_eq!(entry.manifest_text, text);
        assert_eq!(entry.digest, built.digest);
        assert_eq!(entry.component.as_deref(), Some(built.checksum.as_str()));
        assert_eq!(built.checksum, format!("sha256:{}", hex(&Sha256::digest(&wasm))));
        assert_eq!(built.config_digest, format!("sha256:{}", hex(&Sha256::digest(&built.config))));
        let raw: serde_json::Value = serde_json::from_slice(&built.image_manifest).unwrap();
        assert_eq!(raw["annotations"]["org.opencontainers.image.source"], "https://github.com/listen-fire/modules");
    }

    #[test]
    fn publish_copies_reaches_any_host_into_the_entry() {
        let why = "Attio answers a file download with a signed link on a host its documentation does not name.";
        let package = |value: &str| format!(r#"{{"version":"0.14.0","lf":{{"name":"@lf/attio","component":"dist/m.wasm","reaches":["api.attio.com"],"reachesAnyHost":{value}}}}}"#);
        let module = read_module_folder(&made(Made { package: Some(&package(&serde_json::to_string(why).unwrap())), file: Some(8) })).unwrap();
        assert_eq!(module.reaches_any_host.as_deref(), Some(why));
        let text = manifest_text(ManifestParts { module: &module, stated: &stated() }).unwrap();
        assert_eq!(
            text,
            format!(r#"{{"name":"@lf/attio","protocol":2,"protocolMinor":6,"reaches":["api.attio.com"],"reachesAnyHost":"{why}","runs":"component","version":"0.14.0"}}"#)
        );
        let built = build_entry(EntryParts { manifest_text: &text, wasm: b"x", source_url: None });
        let entry = Entry::of_image_manifest(&built.image_manifest).unwrap();
        let read = crate::installed::ModuleManifest::parse(&serde_json::from_str(&entry.manifest_text).unwrap()).unwrap();
        assert!(matches!(read.runs, crate::installed::Runs::Component { reaches_any_host: Some(ref held), .. } if held == why), "{:?}", read.runs);
        for value in ["true", r#""""#, &serde_json::to_string(&"a".repeat(301)).unwrap()] {
            let refused = read_module_folder(&made(Made { package: Some(&package(value)), file: Some(8) })).unwrap_err();
            assert_eq!((refused.code, refused.message.as_str()), ("PUBLISH_MANIFEST_INVALID", "the manifest for @lf/attio would not be valid: lf.reachesAnyHost must be a sentence that says why this module cannot name its hosts."), "{value}");
        }
        let mut preview = Vec::new();
        let ready = Ready { module, at: Address::parse("ghcr.io/acme/attio").unwrap(), wasm: b"x".to_vec(), stated: stated(), built };
        ready.preview(&mut preview).unwrap();
        let preview = String::from_utf8(preview).unwrap();
        assert!(preview.contains(&format!("It may send requests to any host. The module says why: \"{why}\"\nIt names: api.attio.com\n")), "{preview}");
        assert_eq!(ready.to_json(false).get("reachesAnyHost").and_then(Js::as_str), Some(why));
    }

    #[test]
    fn the_image_manifest_is_sorted_and_has_no_spaces() {
        let text = manifest_text(ManifestParts { module: &airtable(), stated: &stated() }).unwrap();
        let built = build_entry(EntryParts { manifest_text: &text, wasm: b"x", source_url: None });
        let file = "sha256:2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881";
        assert_eq!(std::str::from_utf8(&built.config).unwrap(), format!(r#"{{"architecture":"wasm","layerDigests":["{file}"],"os":"wasip2"}}"#));
        let annotation = serde_json::to_string(&text).unwrap();
        assert_eq!(
            std::str::from_utf8(&built.image_manifest).unwrap(),
            format!(r#"{{"annotations":{{"io.github.listen-fire.module":{annotation}}},"config":{{"digest":"sha256:17e3f9f5c117aea8bb6f1ed99b7f37fadb4347757e322bc9bfc244de8a43f940","mediaType":"application/vnd.wasm.config.v0+json","size":128}},"layers":[{{"digest":"{file}","mediaType":"application/wasm","size":1}}],"mediaType":"application/vnd.oci.image.manifest.v1+json","schemaVersion":2}}"#)
        );
    }

    #[test]
    fn publish_refuses_a_manifest_add_would_refuse() {
        let module = ModuleFolder { reaches: vec!["API.airtable.com".into()], ..airtable() };
        assert_eq!(manifest_text(ManifestParts { module: &module, stated: &stated() }).unwrap_err().code, "PUBLISH_MANIFEST_INVALID");
    }

    #[test]
    fn a_module_folder_is_read_from_its_package() {
        let dir = made(Made { package: Some(r#"{"version":"0.14.0","repository":{"url":"https://github.com/listen-fire/modules.git"},"lf":{"name":"@lf/airtable","component":"dist/m.wasm","reaches":["api.airtable.com"]}}"#), file: Some(8) });
        let module = read_module_folder(&dir).unwrap();
        assert_eq!(module.folder, *dir);
        assert_eq!(module.name, "@lf/airtable");
        assert_eq!(module.version, semver::Version::new(0, 14, 0));
        assert_eq!(module.wasm, dir.join("dist/m.wasm"));
        assert_eq!(module.reaches, vec!["api.airtable.com".to_string()]);
        assert_eq!(module.source_url.as_deref(), Some("https://github.com/listen-fire/modules"));
    }

    #[test]
    fn a_module_folder_is_refused_by_name() {
        let named = |version: &str, lf: &str| format!(r#"{{"version":"{version}","lf":{lf}}}"#);
        let full = r#"{"name":"@lf/airtable","component":"dist/m.wasm"}"#;
        let too_large = most_component_bytes() + 1;
        // (package.json, file length, code, the message's start after "<folder>/" or "<folder>/dist/m.wasm")
        let cases: Vec<(Option<String>, Option<u64>, &str, &str)> = vec![
            (None, None, "PUBLISH_FOLDER_UNREADABLE", "package.json cannot be read: it is not there."),
            (Some("[]".into()), None, "PUBLISH_FOLDER_UNREADABLE", "package.json cannot be read: it is not a JSON object."),
            (Some(named("0.14.0", r#"{"component":"dist/m.wasm"}"#)), Some(8), "PUBLISH_NO_NAME", "package.json has no lf.name. Add the name programs connect the module by, such as \"lf\": { \"name\": \"@lf/airtable\" }."),
            (Some(named("0.14", full)), Some(8), "PUBLISH_VERSION_INVALID", "package.json gives version \"0.14\", which cannot be a registry tag that listen-fire add reads. Give a version such as 0.14.0, with nothing after \"+\"."),
            (Some(named("0.14.0+abc", full)), Some(8), "PUBLISH_VERSION_INVALID", "package.json gives version \"0.14.0+abc\","),
            // A semantic version that is longer than a tag can be.
            (Some(named(&format!("0.14.0-{}", "a".repeat(130)), full)), Some(8), "PUBLISH_VERSION_INVALID", "package.json gives version \"0.14.0-aaaa"),
            (Some(named("0.14.0", r#"{"name":"@lf/airtable"}"#)), None, "PUBLISH_NOT_A_COMPONENT", "package.json names no lf.component. This listen-fire publishes WebAssembly modules only."),
            (Some(named("0.14.0", full)), None, "PUBLISH_NOT_BUILT", "dist/m.wasm is not built. Build the module first, with lf-build-component from the module kit."),
            (Some(named("0.14.0", full)), Some(too_large), "PUBLISH_TOO_LARGE", "dist/m.wasm is 67.1 MB. listen-fire add takes a module file of at most 67.1 MB."),
        ];
        for (package, file, code, start) in cases {
            let dir = made(Made { package: package.as_deref(), file });
            let refusal = read_module_folder(&dir).unwrap_err();
            assert_eq!(refusal.code, code, "{package:?}");
            assert!(refusal.message.starts_with(&format!("{}/{start}", dir.display())), "{}", refusal.message);
        }
        let invalid = made(Made { package: Some(&named("0.14.0", r#"{"name":"Airtable","component":"dist/m.wasm"}"#)), file: Some(8) });
        assert_eq!(read_module_folder(&invalid).unwrap_err().message, "\"Airtable\" is not a module name. A module name is @scope/name, in lower case letters, digits, \"-\", \"_\" and \".\".");
        let with_role = made(Made { package: Some(&named("0.14.0", r#"{"name":"store=@lf/x","component":"dist/m.wasm"}"#)), file: Some(8) });
        let refused = read_module_folder(&with_role).unwrap_err();
        assert_eq!(refused.code, "MODULE_NAME_INVALID");
        assert_eq!(
            refused.message,
            "\"store=@lf/x\" is not a module name. A module name is @scope/name, in lower case letters, digits, \"-\", \"_\" and \".\". A module that fills a role is written role=@scope/name, with one of the roles models, judge, store, files, limiter, browser, wake, ocr, secrets, movements."
        );
    }

    #[test]
    fn a_component_outside_the_module_s_folder_is_refused_before_it_is_looked_at() {
        let package = |component: &str| format!(r#"{{"version":"0.14.0","lf":{{"name":"@lf/airtable","component":"{component}"}}}}"#);
        for outside in ["/etc/hosts", "../x.wasm", "dist/../../x.wasm", "dist//m.wasm", ""] {
            let dir = made(Made { package: Some(&package(outside)), file: Some(8) });
            let refusal = read_module_folder(&dir).unwrap_err();
            assert_eq!(refusal.code, "PUBLISH_NOT_A_COMPONENT", "{outside}");
            assert_eq!(refusal.message, format!("{}/package.json gives lf.component \"{outside}\". lf.component must name a file inside the module's folder.", dir.display()));
        }
        let inside = made(Made { package: Some(&package("dist/m.wasm")), file: Some(8) });
        assert!(read_module_folder(&inside).is_ok());
    }

    #[test]
    fn a_link_a_folder_or_a_pipe_in_place_of_a_file_is_refused_without_being_read() {
        let package = r#"{"version":"0.14.0","lf":{"name":"@lf/airtable","component":"dist/m.wasm"}}"#;
        let elsewhere = made(Made { package: Some(package), file: Some(8) });

        let linked_package = made(Made { package: None, file: Some(8) });
        std::os::unix::fs::symlink(elsewhere.join("package.json"), linked_package.join("package.json")).unwrap();
        assert_eq!(read_module_folder(&linked_package).unwrap_err().code, "PUBLISH_FOLDER_UNREADABLE");

        let folder_package = made(Made { package: None, file: Some(8) });
        std::fs::create_dir(folder_package.join("package.json")).unwrap();
        assert_eq!(read_module_folder(&folder_package).unwrap_err().code, "PUBLISH_FOLDER_UNREADABLE");

        let pipe_package = made(Made { package: None, file: Some(8) });
        assert!(std::process::Command::new("mkfifo").arg(pipe_package.join("package.json")).status().unwrap().success());
        assert_eq!(read_module_folder(&pipe_package).unwrap_err().code, "PUBLISH_FOLDER_UNREADABLE");

        let linked_file = made(Made { package: Some(package), file: None });
        std::os::unix::fs::symlink(elsewhere.join("dist/m.wasm"), linked_file.join("dist/m.wasm")).unwrap();
        assert_eq!(read_module_folder(&linked_file).unwrap_err().code, "PUBLISH_NOT_BUILT");

        let folder_file = made(Made { package: Some(package), file: None });
        std::fs::create_dir(folder_file.join("dist/m.wasm")).unwrap();
        assert_eq!(read_module_folder(&folder_file).unwrap_err().code, "PUBLISH_NOT_BUILT");

        let pipe_file = made(Made { package: Some(package), file: None });
        assert!(std::process::Command::new("mkfifo").arg(pipe_file.join("dist/m.wasm")).status().unwrap().success());
        assert_eq!(read_module_folder(&pipe_file).unwrap_err().code, "PUBLISH_NOT_BUILT");
    }

    #[test]
    fn a_link_a_folder_or_a_pipe_at_the_module_file_is_not_told_to_build() {
        let package = r#"{"version":"0.14.0","lf":{"name":"@lf/airtable","component":"dist/m.wasm"}}"#;
        let folder_file = made(Made { package: Some(package), file: None });
        std::fs::create_dir(folder_file.join("dist/m.wasm")).unwrap();
        let refusal = read_module_folder(&folder_file).unwrap_err();
        assert_eq!(refusal.message, format!("{}/dist/m.wasm cannot be published: it is not a regular file.", folder_file.display()));
        let missing = made(Made { package: Some(package), file: None });
        assert!(read_module_folder(&missing).unwrap_err().message.ends_with("Build the module first, with lf-build-component from the module kit."));
    }

    #[test]
    fn a_folder_s_path_in_a_message_is_made_safe_to_print() {
        // Longer than a value a registry chose may run: the folder is the person's own, and the advice names it whole.
        let dir = Folder(std::env::temp_dir().join(format!("lf-publish-{}\u{1b}[31mred-{}", uuid::Uuid::new_v4(), "long".repeat(30))));
        std::fs::create_dir_all(&*dir).unwrap();
        let refusal = read_module_folder(&dir).unwrap_err();
        assert!(!refusal.message.contains('\u{1b}'), "{}", refusal.message);
        assert_eq!(refusal.message, format!("{}/package.json cannot be read: it is not there.", escaped(&dir.display().to_string())));
    }

    fn with_repository(repository: &str) -> Folder {
        made(Made { package: Some(&format!(r#"{{"version":"0.14.0","repository":{repository},"lf":{{"name":"@lf/airtable","component":"dist/m.wasm"}}}}"#)), file: Some(8) })
    }

    #[test]
    fn a_repository_address_that_holds_a_credential_is_refused_without_naming_it() {
        let dir = with_repository(r#"{"url":"https://alice:ghp_x@github.com/o/r.git"}"#);
        let refusal = read_module_folder(&dir).unwrap_err();
        assert_eq!(refusal.code, "PUBLISH_REPOSITORY_INVALID");
        assert_eq!(
            refusal.message,
            format!("{}/package.json gives a repository address on github.com that holds a user name or password. Publish would make it public. Remove it from repository.", dir.display())
        );
        assert!(!refusal.message.contains("alice") && !refusal.message.contains("ghp_x"), "{}", refusal.message);
        let user_only = with_repository(r#""https://ghp_x@github.com/o/r""#);
        assert_eq!(read_module_folder(&user_only).unwrap_err().code, "PUBLISH_REPOSITORY_INVALID");
    }

    #[test]
    fn only_a_plain_https_repository_address_is_published() {
        let source = |repository: &str| read_module_folder(&with_repository(repository)).unwrap().source_url;
        assert_eq!(source(r#"{"url":"https://github.com/o/r.git"}"#).as_deref(), Some("https://github.com/o/r"));
        assert_eq!(source(r#""https://github.com/o/r""#).as_deref(), Some("https://github.com/o/r"));
        for not_published in [r#"{"url":"https://github.com/o/r.git?x=1"}"#, r#""https://github.com/o/r#readme""#, r#""git+https://github.com/o/r.git""#, r#""github:o/r""#, r#""https://""#, r#""git+https://u:p@github.com/o/r.git""#, "7"] {
            assert_eq!(source(not_published), None, "{not_published}");
        }
    }

    #[test]
    fn a_package_file_over_a_mebibyte_is_refused_unread() {
        let dir = made(Made { package: None, file: None });
        std::fs::File::create(dir.join("package.json")).unwrap().set_len(1024 * 1024 + 1).unwrap();
        let refusal = read_module_folder(&dir).unwrap_err();
        assert_eq!(refusal.code, "PUBLISH_FOLDER_UNREADABLE");
        assert_eq!(refusal.message, format!("{}/package.json cannot be read: it is larger than 1 MiB, the most listen-fire reads of a package.json.", dir.display()));
    }

    #[test]
    fn a_link_in_the_way_to_the_module_file_is_refused() {
        let package = r#"{"version":"0.14.0","lf":{"name":"@lf/airtable","component":"dist/m.wasm"}}"#;
        let elsewhere = made(Made { package: None, file: Some(8) });
        let dir = made(Made { package: Some(package), file: None });
        std::fs::remove_dir(dir.join("dist")).unwrap();
        std::os::unix::fs::symlink(elsewhere.join("dist"), dir.join("dist")).unwrap();
        let refusal = read_module_folder(&dir).unwrap_err();
        assert_eq!(refusal.code, "PUBLISH_NOT_A_COMPONENT");
        assert_eq!(refusal.message, format!("{}/package.json gives lf.component \"dist/m.wasm\". lf.component must name a file inside the module's folder.", dir.display()));
    }

    #[test]
    fn a_package_of_the_wrong_shape_is_refused_by_name() {
        let wrong = |package: &str| read_module_folder(&made(Made { package: Some(package), file: Some(8) })).unwrap_err().code;
        assert_eq!(wrong(r#"{"version":"0.14.0","lf":"x"}"#), "PUBLISH_NO_NAME");
        assert_eq!(wrong(r#"{"version":"0.14.0","lf":{"name":7,"component":"dist/m.wasm"}}"#), "PUBLISH_NO_NAME");
        assert_eq!(wrong(r#"{"version":"0.14.0","lf":{"name":"@lf/airtable","component":7}}"#), "PUBLISH_NOT_A_COMPONENT");
        assert_eq!(wrong(r#"{"version":14,"lf":{"name":"@lf/airtable","component":"dist/m.wasm"}}"#), "PUBLISH_VERSION_INVALID");
        assert_eq!(wrong(r#"{"version":"0.14.0","lf":{"name":"@lf/airtable","component":"dist/m.wasm","reaches":["a.com",7]}}"#), "PUBLISH_MANIFEST_INVALID");
        assert_eq!(wrong(r#"{"version":"0.14.0","lf":{"name":"@lf/airtable","component":"dist/m.wasm","reaches":"a.com"}}"#), "PUBLISH_MANIFEST_INVALID");
    }

    #[test]
    fn a_prerelease_version_is_accepted_and_is_the_tag_as_written() {
        let dir = made(Made { package: Some(r#"{"version":"0.14.0-beta.1","lf":{"name":"@lf/airtable","component":"dist/m.wasm"}}"#), file: Some(8) });
        assert_eq!(read_module_folder(&dir).unwrap().version.to_string(), "0.14.0-beta.1");
    }

    fn address_of(of: Destination<'_>) -> Result<String, Refusal> {
        destination(of).map(|at| at.to_string())
    }

    #[test]
    fn every_module_needs_to() {
        let at = |name: &str, to: Option<&str>| address_of(Destination { name, folder: Path::new("m"), to });
        for name in ["@lf/airtable", "@acme/crm"] {
            let needed = at(name, None).unwrap_err();
            assert_eq!(needed.code, "PUBLISH_ADDRESS_NEEDED");
            assert_eq!(needed.message, format!("{name} needs an address to be published to. Say where: listen-fire modules publish m --to <registry>/<path>"));
        }
        assert_eq!(at("@lf/airtable", Some("ghcr.io/acme/airtable")).unwrap(), "ghcr.io/acme/airtable");
        assert_eq!(at("@acme/crm", Some("ghcr.io/acme/crm")).unwrap(), "ghcr.io/acme/crm");
        assert_eq!(at("@lf/airtable", Some("not an address")).unwrap_err().code, "REGISTRY_ADDRESS_INVALID");
    }

    fn in_made(dir: &Folder) -> ModuleFolder {
        ModuleFolder { folder: dir.to_path_buf(), wasm: dir.join("dist/m.wasm"), ..airtable() }
    }

    #[test]
    fn the_module_file_is_read_whole_and_once() {
        let dir = made(Made { package: None, file: None });
        std::fs::write(dir.join("dist/m.wasm"), b"\0asm bytes").unwrap();
        assert_eq!(read_module_file(&in_made(&dir)).unwrap(), b"\0asm bytes");
    }

    #[test]
    fn a_link_or_a_pipe_put_at_the_module_file_after_it_was_looked_at_is_not_read() {
        let elsewhere = made(Made { package: None, file: Some(8) });
        let linked = made(Made { package: None, file: None });
        std::os::unix::fs::symlink(elsewhere.join("dist/m.wasm"), linked.join("dist/m.wasm")).unwrap();
        let refused = read_module_file(&in_made(&linked)).unwrap_err();
        assert_eq!(refused.code, "PUBLISH_NOT_BUILT");
        assert_eq!(refused.message, format!("{}/dist/m.wasm cannot be published: it is a link, and listen-fire publishes only a real file.", linked.display()));

        let piped = made(Made { package: None, file: None });
        assert!(std::process::Command::new("mkfifo").arg(piped.join("dist/m.wasm")).status().unwrap().success());
        assert_eq!(read_module_file(&in_made(&piped)).unwrap_err().message, format!("{}/dist/m.wasm cannot be published: it is not a regular file.", piped.display()));

        let gone = made(Made { package: None, file: None });
        assert_eq!(read_module_file(&in_made(&gone)).unwrap_err().code, "PUBLISH_NOT_BUILT");
    }

    #[test]
    fn a_module_file_that_grew_past_the_limit_is_refused_unread() {
        let dir = made(Made { package: None, file: Some(most_component_bytes() + 1) });
        let refused = read_module_file(&in_made(&dir)).unwrap_err();
        assert_eq!(refused.code, "PUBLISH_TOO_LARGE");
        assert!(refused.message.starts_with(&format!("{}/dist/m.wasm is 67.1 MB.", dir.display())), "{}", refused.message);
    }

    #[test]
    fn sizes_are_shown_in_megabytes_to_a_tenth() {
        assert_eq!(megabytes(67_108_864), "67.1");
        assert_eq!(megabytes(50_000), "0.1");
        assert_eq!(megabytes(49_999), "0.0");
        assert_eq!(megabytes(u64::MAX), "18446744073709.6");
    }

    const AT_PIPEDRIVE: &str = "ghcr.io/acme/pipedrive";

    /// `modules publish <folder> --json`, its exit code and the one document it printed.
    fn published_json(folder: &Path, to: Option<&str>, dry_run: bool) -> (i32, Js) {
        let mut out = Vec::new();
        let code = block_on(publish(Publishing { folder, to, dry_run, json: true, out: &mut out })).unwrap_or_else(|e| panic!("not answered in JSON: {e}"));
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        (code, Js::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{e}: {text}")))
    }

    #[test]
    fn a_dry_run_with_json_is_one_object_that_says_nothing_was_published() {
        let (module, bytes) = pipedrive();
        let (code, doc) = published_json(&module.folder, Some(AT_PIPEDRIVE), true);
        assert_eq!(code, 0);
        let minor = doc.get("protocolMinor").and_then(|m| match m { Js::Num(n) => n.as_u64(), _ => None }).expect("a protocolMinor");
        // The entry's digest covers the manifest, which holds the stated minor, so it is read back here;
        // registry_publish.test.ts proves it is the digest the registry holds and the one `add` by name accepts.
        let digest = doc.get("digest").and_then(Js::as_str).expect("a digest").to_string();
        assert!(crate::module_source::is_digest(&digest) && digest != sha256_of(&bytes), "{digest}");
        let expected = Js::Obj(crate::obj! {
            "module" => Js::str("@lf/pipedrive"),
            "version" => Js::str(module.version.to_string()),
            "address" => Js::str(AT_PIPEDRIVE),
            "checksum" => Js::str(sha256_of(&bytes)),
            "digest" => Js::str(digest),
            "size" => Js::Num(bytes.len().into()),
            "reaches" => Js::strings(["api.pipedrive.com"]),
            "reachesAnyHost" => Js::Null,
            "protocol" => Js::Num(2.into()),
            "protocolMinor" => Js::Num(minor.into()),
            "published" => Js::Bool(false),
        });
        assert_eq!(doc.to_json(), expected.to_json());
    }

    #[test]
    fn each_refusal_with_json_is_one_object_with_the_error_and_its_code() {
        let (_, wasm) = pipedrive();
        let full = r#""name":"@lf/airtable","component":"dist/m.wasm""#;
        let package = |version: &str, lf: &str| format!(r#"{{"version":"{version}","lf":{{{lf}}}}}"#);
        let built = |name: &str| {
            let dir = made(Made { package: Some(&package("0.14.0", &format!(r#""name":"{name}","component":"dist/m.wasm""#))), file: None });
            std::fs::write(dir.join("dist/m.wasm"), &wasm).unwrap();
            dir
        };
        let too_large = most_component_bytes() + 1;
        // (the folder, --to, --dry-run, the code)
        let cases: Vec<(Folder, Option<&str>, bool, &str)> = vec![
            (made(Made { package: None, file: None }), None, true, "PUBLISH_FOLDER_UNREADABLE"),
            (made(Made { package: Some(&package("0.14.0", r#""component":"dist/m.wasm""#)), file: Some(8) }), None, true, "PUBLISH_NO_NAME"),
            (made(Made { package: Some(&package("0.14.0", r#""name":"Airtable","component":"dist/m.wasm""#)), file: Some(8) }), None, true, "MODULE_NAME_INVALID"),
            (made(Made { package: Some(&package("0.14", full)), file: Some(8) }), None, true, "PUBLISH_VERSION_INVALID"),
            (made(Made { package: Some(&package("0.14.0", r#""name":"@lf/airtable""#)), file: None }), None, true, "PUBLISH_NOT_A_COMPONENT"),
            (made(Made { package: Some(&package("0.14.0", full)), file: None }), None, true, "PUBLISH_NOT_BUILT"),
            (made(Made { package: Some(&package("0.14.0", full)), file: Some(too_large) }), None, true, "PUBLISH_TOO_LARGE"),
            (made(Made { package: Some(&package("0.14.0", &format!(r#"{full},"reaches":"api.airtable.com""#))), file: Some(8) }), None, true, "PUBLISH_MANIFEST_INVALID"),
            (made(Made { package: Some(r#"{"version":"0.14.0","repository":"https://me:secret@github.com/x","lf":{"name":"@lf/airtable","component":"dist/m.wasm"}}"#), file: Some(8) }), None, true, "PUBLISH_REPOSITORY_INVALID"),
            (made(Made { package: Some(&package("0.14.0", full)), file: Some(8) }), None, true, "PUBLISH_ADDRESS_NEEDED"),
            (made(Made { package: Some(&package("0.14.0", full)), file: Some(8) }), Some("not an address"), true, "REGISTRY_ADDRESS_INVALID"),
            (made(Made { package: Some(&package("0.14.0", r#""name":"@acme/crm","component":"dist/m.wasm""#)), file: Some(8) }), None, true, "PUBLISH_ADDRESS_NEEDED"),
            (made(Made { package: Some(&package("0.14.0", r#""name":"@acme/crm","component":"dist/m.wasm""#)), file: Some(8) }), Some("127.0.0.1:9/acme/crm"), true, "PUBLISH_COMPONENT_REFUSED"),
            (built("@acme/pipedrive2"), Some("127.0.0.1:9/acme/pipedrive2"), true, "PUBLISH_NAME_DISAGREES"),
            (built("@acme/pipedrive"), Some("127.0.0.1:9/acme/pipedrive"), false, "PUBLISH_NO_TOKEN"),
        ];
        assert!(std::env::var("LF_REGISTRY_TOKEN_127_0_0_1___9").is_err(), "a token for 127.0.0.1:9 is set");
        for (folder, to, dry_run, code) in &cases {
            let (exit, doc) = published_json(folder, *to, *dry_run);
            assert_eq!(exit, 1, "{code}");
            assert_eq!(doc.get("code").and_then(Js::as_str), Some(*code), "{}", doc.to_json());
            let Js::Obj(members) = &doc else { panic!("not an object: {}", doc.to_json()) };
            assert_eq!(members.keys().map(String::as_str).collect::<Vec<_>>(), vec!["error", "code"], "{}", doc.to_json());
            let error = doc.get("error").and_then(Js::as_str).unwrap_or_default();
            assert!(!error.is_empty() && !error.ends_with(&format!("({code})")), "{error}");
            if let Err(refused) = read_module_folder(folder) {
                assert_eq!(error, refused.message);
            }
        }
    }

    /// Review M-3: a module every host would refuse for its credential declaration is not published.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_credential_declaration_every_host_refuses_is_not_published() {
        let build = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/declarer/build.mjs");
        let output = std::process::Command::new("node").arg(&build).output().expect("running node (needs Node and `pnpm install`)");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let bytes = std::fs::read(String::from_utf8(output.stdout).unwrap().trim()).unwrap();
        let module = ModuleFolder { name: "@acme/declarer".into(), reaches: vec!["www.googleapis.com".into()], ..airtable() };
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let answer = tokio::task::LocalSet::new().block_on(&runtime, async { manifest_answer_of(Starting { module: &module, bytes: &bytes }).await.ok().expect("the declarer answers its manifest") });
        assert_eq!(
            credentials_held(&module, &answer).unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"declarer\": credentials.jwtBearer.tokenAddress: oauth2.googleapis.com is not among the hosts @acme/declarer lists"
        );
        let listing = ModuleFolder { reaches: vec!["oauth2.googleapis.com".into()], ..module };
        assert_eq!(credentials_held(&listing, &answer), Ok(()));
    }
}
