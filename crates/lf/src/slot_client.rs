//! A core module filling a slot from outside listen-fire, spoken to over adapter
//! protocol 2's HTTP (crate::module_transport): one POST per method, the
//! envelope `{ ok, result }` or `{ ok: false, error }`, the install's
//! declared settings carried on every request. The slots' families are
//! called synchronously (the run host's store and the limiter answer before
//! the caller goes on), so the calls are made on a thread
//! of their own with its own runtime and the caller waits for the answer, as
//! it waited on a database.
//!
//! The module is either reached at its `url` (a remote module: only a
//! manifest on this box), or a process listen-fire starts from its `command` the way
//! it starts every module (crate::module_hosts): on its first call, stopped
//! when idle, started again after a crash, listed for the next listen-fire to reap.
//! It is told where to listen (`MODULE_SOCKET`, else `PORT=0`) and which
//! token to require (`MODULE_TOKEN`), and read off the `listening …` line it
//! prints.
//!
//! Or it is a module that fills the role installed in the project, compiled
//! and kept on a thread of its own for the process (crate::kept_module): the
//! same requests go to it as calls of its `handle`, and its answers are read
//! by the same envelope rules.
//!
//! Its manifest is read once, before any other method it is asked, and
//! checked against the adapter protocol range listen-fire speaks
//! (crate::protocol::protocol_standing): a module outside it is refused by
//! name at the first call, or as a session opens for one the session starts.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use crate::core::ProcessModule;
use crate::json::{Js, Obj};
use crate::module_hosts::{Launch, Lease, ModuleProcess};
use crate::obj;
use crate::outgoing_auth::OutgoingAuth;
use crate::protocol::PROTOCOL_VERSION;

/// How long a started module has to say where it listens.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// Why a call failed: the module's own `{ code, message, data? }`, or the host's own fault. Which of
/// the two is `decided`, set where the failure happens, never read from the code. It is private, so
/// only this module's constructors make one.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotError {
    pub code: String,
    pub message: String,
    pub data: Option<Js>,
    decided: Decided,
}

/// Who decided a call failed. A module's answer can only ever be `ByTheModule`: whether the host gave
/// up or refused is a fact the host holds, so a module that writes the host's own code says nothing
/// of the host's state (`answered`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decided {
    /// The module, in an error answer of its own.
    ByTheModule,
    /// The host: the module was not reached, or what it answered is not the protocol's.
    Unreached,
    /// The host stopped waiting for the answer: its own limit (`answering_within`), or the deadline it
    /// holds a kept module's call to.
    HostGaveUp,
    /// The host refused the module for the protocol it speaks or for its manifest answer.
    HostRefused,
    /// The host failed the call before the module was asked: refused as busy, out of time waiting for its turn, or
    /// waiting when its copy stopped. The module did nothing for it, so nothing was applied, stored or billed.
    NotSent,
}

/// The code of a module's own error that names none, or names one the host keeps for itself.
pub const MODULE_ERROR_CODE: &str = "module_error";

/// The code of a module that was not reached, or answered something that is not the protocol's.
pub const TRANSPORT_CODE: &str = "transport";

/// The code of a module refused for the adapter protocol it speaks: its
/// message names the module itself, so it is passed on as it is.
pub const PROTOCOL_REFUSED_CODE: &str = "protocol_refused";

/// The code of a module that fills a role refused for what its manifest answer says of it: its
/// message names the module itself.
pub const MANIFEST_REFUSED_CODE: &str = "manifest_refused";

/// The code of a call the module did not answer within its time: listen-fire's own limit
/// (`answering_within`), or the deadline a kept module is held to. Its message names the module.
pub const UNANSWERED_CODE: &str = "unanswered";

/// The code of a call that failed before the module was asked for it.
pub const NOT_SENT_CODE: &str = "not_sent";

/// The codes the host gives its own faults. A module's error that carries one is given
/// `MODULE_ERROR_CODE` instead, its text kept, so no code the host passes on misnames who failed.
const HOST_CODES: [&str; 5] = [TRANSPORT_CODE, UNANSWERED_CODE, NOT_SENT_CODE, PROTOCOL_REFUSED_CODE, MANIFEST_REFUSED_CODE];

impl From<crate::secrets_family::SecretError> for SlotError {
    /// A token the host could not make or keep for a role module's call: refused by the host, by the error's name.
    fn from(error: crate::secrets_family::SecretError) -> SlotError {
        SlotError::refused_by_the_host(error.name(), error.message())
    }
}

/// A process the checks of its start refused reaches the caller under the refusal's own name, so `runs show` names
/// the cause; any other failed start is the module not reached.
impl From<crate::module_hosts::NotStarted> for SlotError {
    fn from(not_started: crate::module_hosts::NotStarted) -> SlotError {
        match not_started {
            crate::module_hosts::NotStarted::Refused(refusal) => SlotError::refused(refusal.code, refusal.message),
            crate::module_hosts::NotStarted::Failed(message) => SlotError::transport(message),
        }
    }
}

impl SlotError {
    fn transport(message: String) -> SlotError {
        SlotError { code: TRANSPORT_CODE.into(), message, data: None, decided: Decided::Unreached }
    }

    fn refused(code: &str, message: String) -> SlotError {
        SlotError { code: code.into(), message, data: None, decided: Decided::HostRefused }
    }

    /// The module's own error, under the code it wrote unless that is one the host keeps for itself.
    pub fn of_the_module(code: &str, message: String, data: Option<Js>) -> SlotError {
        let code = if HOST_CODES.contains(&code) { MODULE_ERROR_CODE } else { code };
        SlotError { code: code.into(), message, data, decided: Decided::ByTheModule }
    }

    /// A refusal the host decided before the module was asked: its message stands alone.
    pub fn refused_by_the_host(code: &str, message: String) -> SlotError {
        SlotError::refused(code, message)
    }

    /// An error whose message stands alone (it names the module already):
    /// the module unreachable, or refused for its protocol.
    pub fn stands_alone(&self) -> bool {
        match self.decided {
            Decided::Unreached | Decided::HostGaveUp | Decided::HostRefused | Decided::NotSent => true,
            Decided::ByTheModule => false,
        }
    }

    /// The module was not reached, or did not answer: listen-fire's own fault text, not the module's.
    fn is_fault(&self) -> bool {
        match self.decided {
            Decided::Unreached | Decided::HostGaveUp | Decided::NotSent => true,
            Decided::ByTheModule | Decided::HostRefused => false,
        }
    }

    /// Who decided the call failed.
    pub fn decided(&self) -> Decided {
        self.decided
    }

    /// The host stopped waiting for the call's answer.
    pub fn host_gave_up(&self) -> bool {
        self.decided == Decided::HostGaveUp
    }
}

/// How long one call may take, and whether a module that just failed to answer
/// in time is spared it (`answer_within`).
#[derive(Clone, Copy)]
struct Within {
    limit: Duration,
    heeds_silence: bool,
}

/// Where one call's answer goes: to a caller waiting on its own thread, or to one awaiting it.
enum Reply {
    Waiting(mpsc::Sender<Result<Js, SlotError>>),
    Awaiting(tokio::sync::oneshot::Sender<Result<Js, SlotError>>),
}

impl Reply {
    fn send(self, answer: Result<Js, SlotError>) {
        // A caller that stopped waiting has nothing left to tell.
        let _ = match self {
            Reply::Waiting(reply) => reply.send(answer).map_err(drop),
            Reply::Awaiting(reply) => reply.send(answer).map_err(drop),
        };
    }
}

/// A method and its request body, how long it may take, and where its answer goes.
struct Job {
    method: String,
    params: Obj,
    settings: Obj,
    within: Option<Within>,
    answer_most: Option<u64>,
    secrets: Lent,
    reply: Reply,
}

/// The secrets store of the thread that asked for a call, lent to the thread that makes it: a kept role module's
/// token is made, kept and read through the store its caller opened, whichever thread the call runs on.
type Lent = Option<Arc<dyn crate::secrets_slot::SecretsStore>>;

/// One slot module process reached from this thread: its slot (`kind`: the
/// slot's name), its process, and the module as its client reaches it, so
/// a session can read its manifest.
#[derive(Clone)]
pub struct SlotProcess {
    pub kind: String,
    pub process: ModuleProcess,
    pub reached: Reached,
}

thread_local! {
    /// The slots' module processes reached from this thread, one per
    /// process: a session opened here starts the ones its role needs.
    static SLOT_PROCESSES: std::cell::RefCell<Vec<SlotProcess>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn started_on_this_thread(slot: SlotProcess) {
    SLOT_PROCESSES.with(|all| {
        let mut all = all.borrow_mut();
        all.retain(|known| !known.process.is_same_process(&slot.process));
        all.push(slot);
    });
}

/// The slots' module processes reached from this thread so far.
pub fn slot_processes() -> Vec<SlotProcess> {
    SLOT_PROCESSES.with(|all| all.borrow().clone())
}

/// A kept module reached from this thread, held weakly: it is unloaded when its slot lets it go,
/// not kept on by being listed here.
#[cfg(feature = "wasm")]
struct KeptEntry {
    kind: String,
    label: String,
    kept: std::sync::Weak<crate::kept_module::KeptModule>,
    standing: Arc<Standing>,
}

#[cfg(feature = "wasm")]
thread_local! {
    static KEPT: std::cell::RefCell<Vec<KeptEntry>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(feature = "wasm")]
fn kept_on(entry: KeptEntry) {
    KEPT.with(|all| {
        let mut all = all.borrow_mut();
        all.retain(|known| known.kept.strong_count() > 0);
        all.push(entry);
    });
}

/// The kept modules reached from this thread that are still kept (crate::kept_module).
#[cfg(feature = "wasm")]
pub fn kept_on_this_thread() -> Vec<crate::kept_module::KeptSlot> {
    KEPT.with(|all| {
        all.borrow()
            .iter()
            .filter_map(|entry| {
                let reached = Reached { label: entry.label.clone(), target: Target::Kept(entry.kept.upgrade()?), auth: None, standing: entry.standing.clone() };
                Some(crate::kept_module::KeptSlot { kind: entry.kind.clone(), reached })
            })
            .collect()
    })
}

/// A slot module as its client reaches it: where, under what auth, and its
/// manifest, read once and checked against the protocol range listen-fire speaks.
#[derive(Clone)]
pub struct Reached {
    label: String,
    target: Target,
    auth: Option<OutgoingAuth>,
    standing: Arc<Standing>,
}

/// What a refusal names, the manifest request, and the manifest once read
/// and accepted. A failed read is not kept: the next call reads again.
struct Standing {
    name: String,
    slot: String,
    /// Where a process module's `package.json` names it; a kept module has none.
    dir: Option<PathBuf>,
    manifest_body: String,
    /// What a kept module that fills a role must say of itself; None for a process.
    #[cfg(feature = "wasm")]
    role: Option<RoleStanding>,
    /// Kept by whichever read is accepted first. Two reads at once each ask the module, rather
    /// than one waiting on the other: the other may be a future on a thread that is itself
    /// waiting on this one (a session's open reads it while an external's start, on the same
    /// thread, waits on the slot's calling thread), and would never finish.
    accepted: std::sync::OnceLock<Accepted>,
}

/// A manifest answer that was read and accepted.
struct Accepted {
    manifest: Js,
    /// The settings a module that fills a role declares (crate::core::settings_declared); none for a process.
    declared: Vec<crate::core::Setting>,
    /// The one credential a module that fills a role declares, which its install entry fills; none for a process.
    credential: Option<crate::oauth2::Declaration>,
}

/// What a module that fills a role must say of itself in its manifest answer, and what it is lent
/// once it has.
#[cfg(feature = "wasm")]
struct RoleStanding {
    written: String,
    /// The name it was installed under, without its role (`@lf/postgres`).
    name: String,
    slot: crate::core::Slot,
    lends: crate::core::Lends,
    /// Every field of its entry, `lf_tls_roots` among them: what its addresses are read from.
    fields: BTreeMap<String, String>,
    /// The hosts its package lists, which a `jwtBearer` credential's token address is held to; None refuses one.
    hosts: Option<crate::oauth2::PackageHosts>,
    /// The install entry its token is made from, when it declares a `jwtBearer` credential.
    entry: crate::core::InstallEntry,
}

/// What a module that fills a role must say of itself in its manifest answer: the role and the name
/// it was installed or is published under.
#[cfg(feature = "wasm")]
#[derive(Clone, Copy)]
pub struct RoleAnswer<'a> {
    pub written: &'a str,
    /// Without its role (`@lf/postgres`).
    pub name: &'a str,
    pub slot: crate::core::Slot,
}

/// The checks every manifest answer of a module that fills a role meets, in the one place it is
/// read, by every command that reads one: an object, under the protocol listen-fire speaks, naming
/// the role and the name, declaring settings listen-fire can keep. Its settings, once they pass.
#[cfg(feature = "wasm")]
pub fn role_answer(role: RoleAnswer<'_>, manifest: &Js) -> Result<Vec<crate::core::Setting>, SlotError> {
    let RoleAnswer { written, name, slot } = role;
    let refused = |message: String| SlotError::refused(MANIFEST_REFUSED_CODE, message);
    let other = match manifest {
        Js::Obj(_) => None,
        Js::Null => Some("null"),
        Js::Bool(_) => Some("true or false"),
        Js::Num(_) => Some("a number"),
        Js::Str(_) => Some("a text"),
        Js::Arr(_) => Some("a list"),
    };
    if let Some(other) = other {
        return Err(refused(format!("{written}'s manifest answer is {other}, not an object")));
    }
    let speaker = crate::protocol::Speaker { name: written, slot: Some(slot.name()), package: None };
    crate::protocol::protocol_standing(manifest, &speaker).map_err(|message| SlotError::refused(PROTOCOL_REFUSED_CODE, message))?;
    let said = |key: &str| manifest.get(key).and_then(Js::as_str).map(crate::installed::shown).unwrap_or_else(|| "(none)".to_string());
    if manifest.get("slot").and_then(Js::as_str) != Some(slot.name()) {
        return Err(refused(format!("{written}'s manifest names the slot {}, not {}", said("slot"), slot.name())));
    }
    if manifest.get("name").and_then(Js::as_str) != Some(name) {
        return Err(refused(format!("{written}'s manifest names the module {}, not {name}", said("name"))));
    }
    crate::core::settings_declared(written, manifest).map_err(refused)
}

/// The one credential a module that fills a role may declare, which its install entry fills, held to the rules
/// an adapter's credentials are (crate::oauth2::refuse_declarations). The answer has passed `role_answer`.
#[cfg(feature = "wasm")]
pub fn role_credential(role: RoleAnswer<'_>, manifest: &Js, hosts: Option<crate::oauth2::PackageHosts>) -> Result<Option<crate::oauth2::Declaration>, SlotError> {
    let RoleAnswer { written, name, .. } = role;
    let refused = |message: String| SlotError::refused(MANIFEST_REFUSED_CODE, message);
    let mut declarations = crate::oauth2::declarations_of(manifest).map_err(|error| refused(error.text(written, |expected| format!("{written}'s manifest: {expected}"))))?;
    if declarations.len() > 1 {
        return Err(refused(format!("{written}'s manifest declares {} credentials; a module that fills a role declares at most one, which its install fills", declarations.len())));
    }
    let names = |key: &str| -> Vec<String> { manifest.get(key).and_then(Js::as_array).unwrap_or_default().iter().filter_map(|item| item.get("name").or(Some(item)).and_then(Js::as_str)).map(str::to_string).collect() };
    let (methods, settings) = (names("methods"), names("settings"));
    let declaring = crate::oauth2::DeclaredBy {
        module: written,
        package: name,
        reaching: crate::oauth2::Reaching::Component(hosts),
        methods: &methods,
        inputs: crate::oauth2::Inputs { settings: &settings, ..crate::oauth2::Inputs::default() },
    };
    crate::oauth2::refuse_declarations(&declaring, &declarations).map_err(refused)?;
    // Only a jwtBearer credential gets a token and a `credential` beside the settings; any other would never be served.
    if let Some(declared) = declarations.first() {
        let kind = match declared.kind {
            crate::oauth2::DeclarationKind::JwtBearer(_) => None,
            crate::oauth2::DeclarationKind::Static => Some("static"),
            crate::oauth2::DeclarationKind::OAuth2(_) => Some("oauth2"),
        };
        if let Some(kind) = kind {
            return Err(refused(format!("{written}'s manifest declares the credential \"{}\" of kind {kind}; only jwtBearer is offered to a role module in this release", declared.name)));
        }
    }
    Ok(declarations.pop())
}

/// Which call of a module that fills a role its settings are for.
#[cfg(feature = "wasm")]
#[derive(Clone, Copy)]
enum RoleCall<'d> {
    /// The first call, which asks what it declares: nothing it declares is known yet.
    Manifest,
    /// Any call after it, under the credential its manifest answer declared, if any.
    Declaring(Option<&'d crate::oauth2::Declaration>),
}

/// The settings a module that fills a role is sent on `call`. Never a field listen-fire writes beside a token
/// declaration's pin, nor the key field the pin names or the credential declares, nor a token or a kept answer
/// field. At the first call nothing declared is known, so a value shaped like a private key is left out too; after
/// it, one left in a module that declares a `jwtBearer` credential, or whose entry is pinned, fails the call by
/// name. A module that declares none, with no pin, is sent every other field as before.
#[cfg(feature = "wasm")]
fn role_settings(written: &str, fields: &BTreeMap<String, String>, call: RoleCall<'_>) -> Result<Obj, SlotError> {
    role_settings_leaving_out(written, fields, call).map(|(settings, _)| settings)
}

/// The lines `connect` prints for a module that fills a role, kept and installed under `fields`: one for each setting
/// its first call leaves out for the shape of its value, naming it and never saying the value.
#[cfg(feature = "wasm")]
pub fn left_out_at_first_call(written: &str, fields: &BTreeMap<String, String>) -> Vec<String> {
    let left_out = role_settings_leaving_out(written, fields, RoleCall::Manifest).map(|(_, left_out)| left_out).unwrap_or_default();
    left_out.into_iter().map(|name| format!("{written}'s first call, which asks what it declares, is not sent the setting {name}: its value is shaped like a private key")).collect()
}

/// `role_settings`, and the names of the settings left out at the first call for the shape of their value.
#[cfg(feature = "wasm")]
fn role_settings_leaving_out(written: &str, fields: &BTreeMap<String, String>, call: RoleCall<'_>) -> Result<(Obj, Vec<String>), SlotError> {
    use crate::oauth2::{JWT_BEARER_TOKEN_FIELDS, TOKEN_HOST_FIELDS, TOKEN_KEPT_FIELDS_FIELD, TOKEN_KEY_FIELD_FIELD};
    use crate::secrets::same_name;
    let stored = |name: &str| fields.iter().find(|(field, value)| same_name(field, name) && !value.is_empty()).map(|(_, value)| value.as_str());
    let stored_key = stored(TOKEN_KEY_FIELD_FIELD);
    let stored_kept: Vec<String> = match stored(TOKEN_KEPT_FIELDS_FIELD) {
        None => Vec::new(),
        Some(text) => serde_json::from_str(text)
            .map_err(|_| SlotError::refused_by_the_host(MANIFEST_REFUSED_CODE, format!("{written}'s install holds {TOKEN_KEPT_FIELDS_FIELD} that is not a list of field names")))?,
    };
    let jwt = match call {
        RoleCall::Declaring(declaration) => declaration.and_then(crate::oauth2::Declaration::jwt_bearer),
        RoleCall::Manifest => None,
    };
    // The declaration's key field and the stored name may differ (a declaration changed since the pin): both are withheld.
    let declared_key = jwt.map(|jwt| jwt.key.as_str());
    let key = declared_key.or(stored_key);
    // The token reaches the module only as `credential`, pinned or not: an entry with no pin (from the environment,
    // or whose pin was removed) can still hold one.
    let withheld = |name: &str| {
        TOKEN_HOST_FIELDS.iter().any(|host| same_name(host, name))
            || name.get(..9).is_some_and(|prefix| prefix.eq_ignore_ascii_case("lf_token_"))
            || declared_key.is_some_and(|key| same_name(key, name))
            || stored_key.is_some_and(|key| same_name(key, name))
            || stored_kept.iter().any(|kept| same_name(kept, name))
            || JWT_BEARER_TOKEN_FIELDS.iter().any(|token| same_name(token, name))
            || jwt.is_some_and(|jwt| jwt.answer_fields().any(|answer| same_name(answer, name)))
    };
    let mut settings = Obj::new();
    let mut left_out = Vec::new();
    for (name, value) in sent(fields).filter(|(name, _)| !withheld(name)) {
        if crate::oauth2::holds_private_key(value) {
            match (call, key) {
                (RoleCall::Manifest, _) => {
                    left_out.push(crate::installed::shown(name));
                    continue;
                }
                (RoleCall::Declaring(_), Some(key)) => {
                    let message = format!("{}: the field {name} holds a private key; {written} is sent every field but {key}", crate::credential_calls::PRIVATE_KEY_IN_FIELD);
                    return Err(SlotError::refused_by_the_host(crate::credential_calls::PRIVATE_KEY_IN_FIELD, message));
                }
                (RoleCall::Declaring(_), None) => {}
            }
        }
        settings.insert(name.clone(), Js::str(value));
    }
    Ok((settings, left_out))
}

#[cfg(feature = "wasm")]
impl RoleStanding {
    fn accept(&self, manifest: &Js) -> Result<(Vec<crate::core::Setting>, Option<crate::oauth2::Declaration>), SlotError> {
        let answer = RoleAnswer { written: &self.written, name: &self.name, slot: self.slot };
        let declared = role_answer(answer, manifest)?;
        let mut credential = role_credential(answer, manifest, self.hosts.clone())?;
        // The operator's token address, as an adapter's install gives it: the pin is of the declaration after it.
        let token_url = self.fields.get(crate::externals::TOKEN_URL_OVERRIDE_FIELD).filter(|url| !url.is_empty());
        if let (Some(url), Some(crate::oauth2::DeclarationKind::JwtBearer(jwt))) = (token_url, credential.as_mut().map(|declared| &mut declared.kind)) {
            crate::oauth2::token_address_override(&self.written, jwt, url).map_err(|message| SlotError::refused(MANIFEST_REFUSED_CODE, message))?;
        }
        Ok((declared, credential))
    }

    /// One call to a module whose manifest declared the `jwtBearer` credential `declaration`, carrying the token the
    /// host makes from its install entry, through the path an adapter's calls take: the token made before the first
    /// call, made again when it nears its end or the module says the vendor refused it (crate::secrets_family::with_secret),
    /// under the pin, the gap between attempts and the limits an adapter's exchange is held to.
    async fn with_token<F, Fut>(&self, token: TokenOf<'_>, mut call: F) -> Result<Js, SlotError>
    where
        F: FnMut(Option<Js>) -> Fut,
        Fut: std::future::Future<Output = Result<Js, SlotError>>,
    {
        let TokenOf { declaration, secrets } = token;
        let written = &self.written;
        let entry = match &self.entry {
            crate::core::InstallEntry::BeingWritten => return call(None).await,
            crate::core::InstallEntry::Missing => {
                let message = format!("{written} declares a jwtBearer credential, and no install entry fills it: run listen-fire connect {written}");
                return Err(SlotError::refused_by_the_host(MANIFEST_REFUSED_CODE, message));
            }
            crate::core::InstallEntry::Held(entry) => entry,
        };
        let refused = |message: String| SlotError::refused_by_the_host(crate::oauth2::DECLARATION_REFUSED, message);
        let jwt = declaration.jwt_bearer().ok_or_else(|| refused(format!("{written}'s credential \"{}\" is not a jwtBearer credential", declaration.name)))?;
        crate::secret_stores::refuse_environment_token_fields(entry, jwt).map_err(refused)?;
        let module = crate::module_name::ModuleName::parse(written).map_err(|refusal| refused(refusal.to_string()))?;
        let pin = crate::token_pin::pin_for_role(declaration, &module).ok_or_else(|| refused(format!("{written}'s credential \"{}\" has no pin", declaration.name)))?;
        let family = crate::secret_stores::secrets_in(entry, secrets);
        // A role module's token exchanges are not counted toward a run's requests, as its own web requests are not.
        let refresher = crate::credential_calls::jwt_bearer_refresher(crate::credential_calls::JwtBearerRefreshing { module: written, credential: &entry.name, jwt, pin }, None);
        let record = family.resolve(&entry.name)?;
        // A token is made before the first call: an entry holds none until then, and one with no end is never stale by time.
        if !crate::oauth2::JWT_BEARER_TOKEN_FIELDS.iter().all(|field| record.fields.get(*field).is_some_and(|value| !value.is_empty())) {
            family.refresh(&entry.name, &record.version, &refresher).await?;
        }
        let vendor_refused = |error: &SlotError| {
            (error.code == "unauthorized" || error.code == crate::protocol::CREDENTIAL_REFUSED_CODE).then(|| format!("module \"{written}\" says: {}", error.message))
        };
        crate::secrets_family::with_secret(&family, &entry.name, Some(&refresher), vendor_refused, |record| {
            let fields: Obj = crate::oauth2::declared_fields(declaration, &record.fields).into_iter().map(|(name, value)| (name, Js::str(&value))).collect();
            call(Some(Js::from(obj! { "name" => Js::str(&declaration.name), "fields" => Js::from(fields) })))
        })
        .await
    }

    /// What the module is lent once its settings are known: nothing, or the addresses they give.
    fn connecting(&self, declared: &[crate::core::Setting]) -> Result<Option<module_component::Connecting>, SlotError> {
        match &self.lends {
            crate::core::Lends::Nothing => Ok(None),
            crate::core::Lends::AfterManifest { project_root } => {
                let lending = crate::lent_connections::Lending { written: &self.written, declared, settings: &self.fields, project_root };
                crate::lent_connections::connecting(lending)
                    .map(Some)
                    .map_err(|refusal| SlotError::refused(MANIFEST_REFUSED_CODE, refusal.to_string()))
            }
        }
    }
}

impl Reached {
    /// The module's manifest, checked: a module outside the protocol range
    /// listen-fire speaks is refused by name (`core module "<name>" (<slot> slot) …`).
    pub async fn manifest(&self) -> Result<Js, SlotError> {
        self.accepted().await.map(|accepted| accepted.manifest.clone())
    }

    /// The manifest answer, read once and checked here, the one place it is read. A module that
    /// fills a role is lent what its command lends it as soon as its answer is accepted, before
    /// any other method reaches it.
    async fn accepted(&self) -> Result<&Accepted, SlotError> {
        let standing = &self.standing;
        if let Some(accepted) = standing.accepted.get() {
            return Ok(accepted);
        }
        let manifest = post_to(&self.label, &self.target, self.auth.as_ref(), Sending { body: standing.manifest_body.clone(), answer_most: crate::role_contract::answer_bound_of(&standing.slot) }).await?;
        #[cfg(feature = "wasm")]
        if let Some(role) = &standing.role {
            let (declared, credential) = role.accept(&manifest)?;
            if let (Some(connecting), Target::Kept(kept)) = (role.connecting(&declared)?, &self.target)
                && standing.accepted.get().is_none()
            {
                kept.lend(connecting).await.map_err(|error| SlotError::transport(crate::installed::shown(&error.to_string())))?;
            }
            return Ok(standing.accepted.get_or_init(|| Accepted { manifest, declared, credential }));
        }
        let package = standing.dir.as_deref().and_then(crate::protocol::Package::in_dir);
        let speaker = crate::protocol::Speaker { name: &standing.name, slot: Some(&standing.slot), package };
        crate::protocol::protocol_standing(&manifest, &speaker).map_err(|message| SlotError::refused(PROTOCOL_REFUSED_CODE, message))?;
        // Its kind alone is compared: the host makes that token only for a module it keeps, whose settings it withholds.
        let declares_jwt_bearer = manifest.get("credentials").and_then(Js::as_array).unwrap_or_default().iter().any(|declared| declared.get("kind").and_then(Js::as_str) == Some("jwtBearer"));
        if declares_jwt_bearer {
            let code = crate::oauth2::DECLARATION_REFUSED;
            let message = format!(
                "{code}: module \"{}\": a role module served as its own process cannot declare a jwtBearer credential; listen-fire makes that token only for a role module that runs as WebAssembly",
                crate::installed::shown(&standing.name)
            );
            return Err(SlotError::refused(code, message));
        }
        Ok(standing.accepted.get_or_init(|| Accepted { manifest, declared: Vec::new(), credential: None }))
    }

    /// `manifest`, its failure as one message.
    pub async fn checked(&self) -> Result<(), String> {
        match self.manifest().await {
            Ok(_) => Ok(()),
            Err(error) if error.decided == Decided::HostRefused => Err(error.message),
            Err(error) => Err(format!("{}: manifest: {}", self.label, error.message)),
        }
    }

    /// One method: the manifest first if it is not yet read, so no other
    /// method reaches a module listen-fire does not speak to.
    async fn send(&self, asking: Asking<'_>) -> Result<Js, SlotError> {
        let Asking { method, params, settings, answer_most, secrets } = asking;
        let accepted = self.accepted().await.map_err(|mut error| {
            if !error.stands_alone() && method != "manifest" {
                error.message = format!("its manifest: {}", error.message);
            }
            error
        })?;
        if method == "manifest" {
            return Ok(accepted.manifest.clone());
        }
        // A module that fills a role is sent its settings as what its manifest answer declared decides, and the token
        // of a `jwtBearer` credential it declared beside them.
        #[cfg(feature = "wasm")]
        if let (Some(role), Target::Kept(kept)) = (&self.standing.role, &self.target) {
            let settings = role_settings(&role.written, &role.fields, RoleCall::Declaring(accepted.credential.as_ref()))?;
            let post = |credential: Option<Js>| {
                let mut body = request(method, params.clone(), &settings);
                if let Some(credential) = credential {
                    body.insert("credential".into(), credential);
                }
                kept_post(&self.label, kept, Sending { body: Js::from(body).to_json(), answer_most })
            };
            return match accepted.credential.as_ref().filter(|declared| declared.jwt_bearer().is_some()) {
                Some(declaration) => role.with_token(TokenOf { declaration, secrets }, post).await,
                None => post(None).await,
            };
        }
        let body = request_body(method, params, &settings);
        #[cfg(feature = "wasm")]
        if let Target::Kept(kept) = &self.target {
            return kept_post(&self.label, kept, Sending { body, answer_most }).await;
        }
        #[cfg(not(feature = "wasm"))]
        let _ = secrets;
        post_to(&self.label, &self.target, self.auth.as_ref(), Sending { body, answer_most }).await
    }
}

/// One method of a module, its params and the settings its client holds, and the most bytes its answer may be.
struct Asking<'a> {
    method: &'a str,
    params: Obj,
    settings: Obj,
    answer_most: Option<u64>,
    secrets: Lent,
}

/// The `jwtBearer` credential a kept role module declared, and the store its install entry is read and kept through.
#[cfg(feature = "wasm")]
struct TokenOf<'a> {
    declaration: &'a crate::oauth2::Declaration,
    secrets: Lent,
}

/// A module as its client reaches it, and the settings every request carries.
struct Calling<'a> {
    /// What its calling thread is named by.
    name: &'a str,
    reached: Reached,
    settings: Obj,
}

pub struct SlotClient {
    /// The module, as messages name it ("the store module acme_store").
    pub label: String,
    reached: Reached,
    jobs: Option<mpsc::Sender<Job>>,
    worker: Option<std::thread::JoinHandle<()>>,
    settings: Obj,
    /// How long `call` waits for an answer; a slot's own to choose.
    within: Option<Duration>,
    /// The most bytes of one answer the host takes from the module; `None` holds it to no limit.
    answer_most: Option<u64>,
    /// Methods asked even while the module is being left alone, each under the
    /// ordinary time: a slot's own to choose.
    always_asked: &'static [&'static str],
}

/// Where the module answers, and the secret it requires.
#[derive(Clone)]
enum Target {
    Url { base_url: String, bearer: Option<String> },
    Process { process: ModuleProcess, token: String },
    #[cfg(feature = "wasm")]
    Kept(Arc<crate::kept_module::KeptModule>),
}

/// The address of a module reached over HTTP, and the secret it requires.
enum Address<'t> {
    Leased(Lease, Option<&'t str>),
    #[cfg(feature = "wasm")]
    Kept(&'t crate::kept_module::KeptModule),
}

impl Target {
    /// The module's address for one call (a process started first if it is
    /// not running), and what the call carries to it; a kept module has none.
    async fn lease(&self) -> Result<Address<'_>, SlotError> {
        match self {
            Target::Url { base_url, bearer } => Ok(Address::Leased(Lease::remote(base_url), bearer.as_deref())),
            Target::Process { process, token } => Ok(Address::Leased(process.lease().await.map_err(SlotError::from)?, Some(token.as_str()))),
            #[cfg(feature = "wasm")]
            Target::Kept(kept) => Ok(Address::Kept(kept)),
        }
    }
}

impl SlotClient {
    /// The module's bare name, for a text that quotes it.
    pub fn module_name(&self) -> &str {
        &self.reached.standing.name
    }

    /// Reach `module` (its url, or a process started from its command),
    /// under its install's `fields` (its settings, its secret, its outgoing auth).
    pub fn start(kind: &str, name: &str, process: &ProcessModule, fields: &BTreeMap<String, String>) -> Result<SlotClient, String> {
        let label = format!("the {kind} module {name}");
        // An installed Node module is checked now, so a refused one is refused before any call; every spawn of its
        // process checks it again (`Launch::node`), as the files may have changed since.
        let checked;
        let node = process.node.clone();
        let process = match &process.node {
            Some(node) => {
                checked = node.process()?;
                &checked
            }
            None => process,
        };
        // Its settings: every field but what proves listen-fire to it and to its platform.
        let declared: Obj = sent(fields).filter(|(k, _)| Some(k.as_str()) != process.auth_field.as_deref()).map(|(k, v)| (k.clone(), Js::str(v))).collect();
        let (target, auth) = match &process.url {
            Some(url) => {
                let auth = OutgoingAuth::of_fields(fields, url).map_err(|e| format!("{label}: {e}"))?;
                (Target::Url { base_url: url.clone(), bearer: process.auth_field.as_ref().and_then(|f| fields.get(f)).cloned() }, auth)
            }
            None => {
                let token = crate::http_out::hex(&crate::http_out::random_bytes(24)?);
                let (program, args) = process.command.split_first().ok_or_else(|| format!("{label} has neither a command nor a url"))?;
                // The host's models door too, as the externals listen-fire starts are
                // told it: a judge module asks its model calls there.
                let asker = crate::host_tokens::Asker { name: name.to_string(), declares_models: process.declares_models, role: crate::core::Slot::of(kind) };
                let host_token = crate::host_tokens::token_for(&format!("role:{kind}:{name}"), asker)?;
                let own = [("PATH".to_string(), std::env::var("PATH").unwrap_or_default()), ("MODULE_TOKEN".to_string(), token.clone())]
                    .into_iter()
                    .chain(crate::serve::externals_host_url().map(|url| ("LF_HOST_URL".to_string(), url.to_string())))
                    .chain([("LF_HOST_TOKEN".to_string(), host_token)]);
                // A Node module's install entry `env` is read again at each spawn, with its command.
                let env = match &node {
                    Some(_) => own.collect(),
                    None => own.chain(process.env.iter().map(|(k, v)| (k.clone(), v.clone()))).collect(),
                };
                let launch = Launch { program: program.clone(), args: args.to_vec(), dir: process.dir.clone(), env, start_timeout: START_TIMEOUT, node: node.clone() };
                let process = ModuleProcess::own(&format!("{kind}:{name}"), &label, launch);
                (Target::Process { process, token }, None)
            }
        };
        let standing = Standing {
            name: name.to_string(),
            slot: kind.to_string(),
            dir: Some(process.dir.clone()),
            manifest_body: request_body("manifest", Obj::new(), &manifest_settings(fields, &declared)),
            #[cfg(feature = "wasm")]
            role: None,
            accepted: std::sync::OnceLock::new(),
        };
        let reached = Reached { label: label.clone(), target, auth, standing: Arc::new(standing) };
        if let Target::Process { process, .. } = &reached.target {
            started_on_this_thread(SlotProcess { kind: kind.to_string(), process: process.clone(), reached: reached.clone() });
        }
        let client = SlotClient::calling(Calling { name, reached, settings: declared })?;
        // Here, the one place a process client is made, so no caller can forget it; `answering_at_most` still overrides.
        Ok(match crate::role_contract::answer_bound_of(kind) {
            Some(bound) => client.answering_at_most(bound),
            None => client,
        })
    }

    /// An installed module that fills a role, kept for the process, under its install's `fields`
    /// (its settings: a kept module is proved to listen-fire by being loaded, so none is held back but
    /// what listen-fire keeps for itself).
    #[cfg(feature = "wasm")]
    pub fn kept(reaching: KeptReaching<'_>) -> Result<SlotClient, String> {
        let KeptReaching { module, slot, kept, fields, entry, lends, hosts } = reaching;
        let written = module.written();
        let declared = role_settings(&written, fields, RoleCall::Manifest).map_err(|error| error.message)?;
        let role = RoleStanding { written: written.clone(), name: module.name(), slot, lends, fields: fields.clone(), hosts, entry };
        let standing = Arc::new(Standing {
            name: written.clone(),
            slot: slot.name().to_string(),
            dir: None,
            manifest_body: request_body("manifest", Obj::new(), &declared),
            role: Some(role),
            accepted: std::sync::OnceLock::new(),
        });
        kept_on(KeptEntry { kind: slot.name().to_string(), label: kept.label.clone(), kept: Arc::downgrade(&kept), standing: standing.clone() });
        let reached = Reached { label: kept.label.clone(), target: Target::Kept(kept), auth: None, standing };
        SlotClient::calling(Calling { name: &written, reached, settings: declared })
    }

    /// The module this client keeps, reached again under other `fields` and lending: a command
    /// that read what the module declares, then sets it up with what it was given, compiles it once.
    pub fn kept_again(&self, fields: &BTreeMap<String, String>, entry: crate::core::InstallEntry, lends: crate::core::Lends) -> Result<SlotClient, String> {
        match &self.reached.target {
            #[cfg(feature = "wasm")]
            Target::Kept(kept) => {
                let role = self.reached.standing.role.as_ref().ok_or_else(|| format!("{} fills no role", self.label))?;
                let module = crate::module_name::ModuleName::parse(&role.written).map_err(|refusal| refusal.to_string())?;
                SlotClient::kept(KeptReaching { module: &module, slot: role.slot, kept: kept.clone(), fields, entry, lends, hosts: role.hosts.clone() })
            }
            Target::Url { .. } | Target::Process { .. } => {
                let _ = (fields, entry, lends);
                Err(format!("{} is not a module listen-fire keeps", self.label))
            }
        }
    }

    /// The settings a module that fills a role declares, its manifest answer read for them if it
    /// has not been yet; none for a module run as a process.
    pub fn declared_settings(&self) -> Result<Vec<crate::core::Setting>, String> {
        self.call_text("manifest", Obj::new())?;
        Ok(self.reached.standing.accepted.get().map(|accepted| accepted.declared.clone()).unwrap_or_default())
    }

    /// The credential a module that fills a role declares, which its install fills, its manifest answer read for
    /// it if it has not been yet; none for a module run as a process.
    pub fn declared_credential(&self) -> Result<Option<crate::oauth2::Declaration>, String> {
        self.call_text("manifest", Obj::new())?;
        Ok(self.reached.standing.accepted.get().and_then(|accepted| accepted.credential.clone()))
    }

    /// The client of `reached`, its calls made on a thread of its own.
    fn calling(calling: Calling<'_>) -> Result<SlotClient, String> {
        let Calling { name, reached, settings: declared } = calling;
        let label = reached.label.clone();
        let (jobs, received) = mpsc::channel::<Job>();
        let worker_reached = reached.clone();
        let worker = std::thread::Builder::new()
            .name(format!("listen-fire {name}"))
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
                let mut silent_until = None;
                while let Ok(Job { method, params, settings, within, answer_most, secrets, reply }) = received.recv() {
                    let call = worker_reached.send(Asking { method: &method, params, settings, answer_most, secrets });
                    let answered = match within {
                        None => runtime.block_on(call),
                        Some(within) => runtime.block_on(answer_within(call, within, &mut silent_until)),
                    };
                    reply.send(answered);
                }
            })
            .map_err(|e| format!("{label}: no thread to call it from: {e}"))?;
        Ok(SlotClient { label, reached, jobs: Some(jobs), worker: Some(worker), settings: declared, within: None, answer_most: None, always_asked: &[] })
    }

    /// `call` fails as a transport fault when the module has not answered
    /// within `within`. For a slot whose calls block the caller's one thread
    /// and whose every caller already treats a failed call as a failed call.
    /// `call_async` is held to the same limit, without the quiet time after a
    /// silence: awaited calls overlap, so one slow call delays no other.
    pub fn answering_within(mut self, within: Duration) -> SlotClient {
        self.within = Some(within);
        self
    }

    /// A role module's answer longer than `bytes` is refused by name (`ROLE_ANSWER_TOO_LARGE`),
    /// counted on the text the module returned, before it is parsed. `start` sets `answer_max_bytes` for every
    /// role this release runs; this sets another number (a test's, or a caller's smaller one).
    pub fn answering_at_most(mut self, bytes: u64) -> SlotClient {
        self.answer_most = Some(bytes);
        self
    }

    /// The limit `answering_within` set, if any.
    pub fn within(&self) -> Option<Duration> {
        self.within
    }

    /// The module, when listen-fire keeps it loaded.
    #[cfg(feature = "wasm")]
    pub fn kept_module(&self) -> Option<&crate::kept_module::KeptModule> {
        match &self.reached.target {
            Target::Url { .. } | Target::Process { .. } => None,
            Target::Kept(kept) => Some(kept),
        }
    }

    /// `methods` are asked even in the time a module is left alone after one
    /// call went unanswered, though each still ends at `answering_within`: for
    /// a call whose loss cannot be redone, which one more wait is cheaper than.
    pub fn always_asking(mut self, methods: &'static [&'static str]) -> SlotClient {
        self.always_asked = methods;
        self
    }

    /// The module's address, its process started if it is not running, kept
    /// from an idle stop while the lease is held; and the secret it requires
    /// (`Authorization: Bearer …`). For a module listen-fire hands on to others (the
    /// browser slot's), which listen-fire cannot start again on their behalf.
    pub async fn hold(&self) -> Result<(Lease, Option<String>), String> {
        match self.reached.target.lease().await.map_err(|e| self.text("start", e))? {
            Address::Leased(lease, bearer) => Ok((lease, bearer.map(str::to_string))),
            #[cfg(feature = "wasm")]
            Address::Kept(_) => Err(format!("{} is not a process", self.label)),
        }
    }

    /// The settings the install gives the module's declared settings.
    pub fn settings(&self) -> Obj {
        self.settings.clone()
    }

    fn named(&self, method: &str, mut error: SlotError) -> SlotError {
        if error.is_fault() {
            error.message = format!("{}: {method}: {}", self.label, error.message);
        }
        error
    }

    /// One method, the caller waiting; its result, or the module's error.
    pub fn call(&self, method: &str, params: Obj) -> Result<Js, SlotError> {
        let (reply, answer) = mpsc::channel();
        self.queue(method, params, Reply::Waiting(reply))?;
        answer.recv().unwrap_or_else(|_| Err(SlotError::transport("no answer".into()))).map_err(|e| self.named(method, e))
    }

    /// `call`, awaited: the job takes its turn on the same calling thread, one at a time, under
    /// the same time limit, while the caller's runtime runs its other tasks.
    pub async fn call_awaited(&self, method: &str, params: Obj) -> Result<Js, SlotError> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.queue(method, params, Reply::Awaiting(reply))?;
        answer.await.unwrap_or_else(|_| Err(SlotError::transport("no answer".into()))).map_err(|e| self.named(method, e))
    }

    fn queue(&self, method: &str, params: Obj, reply: Reply) -> Result<(), SlotError> {
        let jobs = self.jobs.as_ref().ok_or_else(|| SlotError::transport(format!("{} is closed", self.label)))?;
        let within = self.within.map(|limit| Within { limit, heeds_silence: !self.always_asked.contains(&method) });
        let job = Job { method: method.to_string(), params, settings: self.settings.clone(), within, answer_most: self.answer_most, secrets: self.secrets_lent(), reply };
        jobs.send(job).map_err(|_| SlotError::transport(format!("{} is closed", self.label)))
    }

    /// This thread's secrets store, for a call to a kept role module: none for any other module, which is sent no
    /// credential, and whose own thread then holds no handle to the store.
    fn secrets_lent(&self) -> Lent {
        #[cfg(feature = "wasm")]
        if self.reached.standing.role.is_some() {
            return crate::secrets_slot::installed();
        }
        None
    }

    /// One method awaited on the caller's runtime: for a slot whose calls
    /// are long (a model's answer), so the run's other requests go on meanwhile.
    pub async fn call_async(&self, method: &str, params: Obj) -> Result<Js, String> {
        self.call_async_coded(method, params).await.map_err(|e| self.text(method, e))
    }

    /// `call_async`, the module's error kept whole: for a caller that
    /// passes its code on (the OCR door, `unsupported_type`).
    pub async fn call_async_coded(&self, method: &str, params: Obj) -> Result<Js, SlotError> {
        let sent = self.reached.send(Asking { method, params, settings: self.settings.clone(), answer_most: self.answer_most, secrets: self.secrets_lent() });
        let answered = match self.within {
            None => sent.await,
            Some(limit) => tokio::time::timeout(limit, sent).await.unwrap_or_else(|_| Err(unanswered(limit))),
        };
        answered.map_err(|e| self.named(method, e))
    }

    /// A failure as one message: the module's own, after the module and the method.
    pub(crate) fn text(&self, method: &str, error: SlotError) -> String {
        if error.stands_alone() { error.message } else { format!("{}: {method}: {}", self.label, error.message) }
    }

    /// `call`, a failure as one message.
    pub fn call_text(&self, method: &str, params: Obj) -> Result<Js, String> {
        self.call(method, params).map_err(|e| self.text(method, e))
    }
}

impl Drop for SlotClient {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// `call`'s answer, unless it takes longer than `within`. A module that has just
/// not answered, by this limit or by a kept module's own deadline, is not asked
/// again for as long as the limit: one decision makes several calls, and calls
/// queue behind a silent one, so waiting out each would multiply how long
/// its callers wait, and how long a stopping process takes to stop.
async fn answer_within(call: impl std::future::Future<Output = Result<Js, SlotError>>, within: Within, silent_until: &mut Option<Instant>) -> Result<Js, SlotError> {
    let Within { limit, heeds_silence } = within;
    if heeds_silence && silent_until.is_some_and(|until| Instant::now() < until) {
        return Err(SlotError::transport(format!("did not answer within {limit:?} a moment ago, so it was not asked")));
    }
    let answered = tokio::time::timeout(limit, call).await.unwrap_or_else(|_| Err(unanswered(limit)));
    if answered.as_ref().is_err_and(SlotError::host_gave_up) {
        *silent_until = Some(Instant::now() + limit);
    }
    answered
}

/// A call that was not answered within `limit`, as every timer of the host's words it.
pub(crate) fn unanswered(limit: Duration) -> SlotError {
    SlotError { code: UNANSWERED_CODE.into(), message: format!("did not answer within {limit:?}"), data: None, decided: Decided::HostGaveUp }
}

/// The settings a module served as its own process or at a URL is sent when it is asked what it declares. A module
/// that declares a `jwtBearer` credential is refused once its answer is read, so the first call carries none when the
/// install holds a key: a stored key field name, or a value shaped like a private key.
fn manifest_settings(fields: &BTreeMap<String, String>, settings: &Obj) -> Obj {
    let stored_name = fields.iter().any(|(name, value)| crate::secrets::same_name(name, crate::oauth2::TOKEN_KEY_FIELD_FIELD) && !value.is_empty());
    match stored_name || sent(fields).any(|(_, value)| crate::oauth2::holds_private_key(value)) {
        true => Obj::new(),
        false => settings.clone(),
    }
}

/// The fields of an install a module is sent as its settings: none that proves listen-fire to it or to
/// its platform (`outgoing_*`), nor the roots listen-fire checks its connections against.
fn sent(fields: &BTreeMap<String, String>) -> impl Iterator<Item = (&String, &String)> {
    fields.iter().filter(|(k, _)| !k.starts_with("outgoing_") && !crate::externals::KEPT_SETTINGS.iter().any(|kept| k.eq_ignore_ascii_case(kept)))
}

/// An installed module that fills a role, kept for the process, as a client reaches it.
#[cfg(feature = "wasm")]
pub struct KeptReaching<'a> {
    pub module: &'a crate::module_name::ModuleName,
    pub slot: crate::core::Slot,
    pub kept: Arc<crate::kept_module::KeptModule>,
    pub fields: &'a BTreeMap<String, String>,
    /// The install entry its token is made from, when it declares a `jwtBearer` credential.
    pub entry: crate::core::InstallEntry,
    pub lends: crate::core::Lends,
    /// The hosts its package lists (crate::installed::Ready), which a `jwtBearer` credential is held to.
    pub hosts: Option<crate::oauth2::PackageHosts>,
}

/// Every slot request: the envelope, the install's settings, and this
/// listen-fire's release (`hostRelease`, adapter protocol 2.8), so a module
/// serving runners of several releases (a platform's store) answers each by
/// its line. A request without it did not state its sender's release: a runner
/// before 0.15.2, or a host or module that does not set it.
pub(crate) fn request_body(method: &str, params: Obj, settings: &Obj) -> String {
    Js::from(request(method, params, settings)).to_json()
}

fn request(method: &str, params: Obj, settings: &Obj) -> Obj {
    obj! {
        "protocolVersion" => Js::str(PROTOCOL_VERSION),
        "method" => Js::str(method),
        "cacheScopeId" => Js::str("<slot>"),
        "params" => Js::from(params),
        "settings" => Js::from(settings.clone()),
        "hostRelease" => Js::str(env!("CARGO_PKG_VERSION")),
    }
}

async fn post_to(label: &str, target: &Target, auth: Option<&OutgoingAuth>, sending: Sending) -> Result<Js, SlotError> {
    match target.lease().await? {
        Address::Leased(lease, bearer) => post(label, &lease.address, bearer, auth, sending).await,
        // What the module chose to say reaches a message only as `shown` gives it.
        #[cfg(feature = "wasm")]
        Address::Kept(kept) => kept_post(label, kept, sending).await,
    }
}

/// A request to a module, and the most bytes its answer may be.
struct Sending {
    body: String,
    answer_most: Option<u64>,
}

/// One call to a kept module. Its answer is counted as the text it returned, before it is parsed,
/// so an answer past the limit is never copied into a value.
#[cfg(feature = "wasm")]
async fn kept_post(label: &str, kept: &crate::kept_module::KeptModule, call: Sending) -> Result<Js, SlotError> {
    let Sending { body, answer_most } = call;
    let answer = kept.call(body).await.map_err(|error| component_failure(label, error))?;
    if let Some(most) = answer_most.filter(|most| answer.len() as u64 > *most) {
        return Err(answer_too_large(label, Some(answer.len() as u64), most));
    }
    answered(label, answer.as_bytes()).map_err(|error| SlotError { code: crate::installed::shown(&error.code), message: crate::installed::shown(&error.message), ..error })
}

/// A kept module's call that the module runtime ended: past its deadline the host gave up; one that was never sent to it
/// (busy, out of time waiting, waiting when its copy stopped) is `Decided::NotSent`; a trap, a
/// failed load or memory past its limit is a module not reached. A read the host cut short is the host
/// giving up on a call the module did answer, so it is the kind a caller treats as "the module may have acted".
#[cfg(feature = "wasm")]
pub(crate) fn component_failure(label: &str, error: module_component::ComponentError) -> SlotError {
    use module_component::ComponentError;
    let message = crate::installed::shown(&error.to_string());
    match error {
        ComponentError::TimedOut(_) => SlotError { code: UNANSWERED_CODE.into(), message, data: None, decided: Decided::HostGaveUp },
        ComponentError::WaitedOut(_) | ComponentError::Busy { .. } | ComponentError::NotSent(_) => SlotError { code: NOT_SENT_CODE.into(), message, data: None, decided: Decided::NotSent },
        ComponentError::ReadCutShort(cut) | ComponentError::FailedAfterReadCutShort { cut, .. } => {
            let message = crate::installed::shown(&cut.said_for(label));
            SlotError { code: UNANSWERED_CODE.into(), message, data: None, decided: Decided::HostGaveUp }
        }
        ComponentError::Load(_) | ComponentError::Crashed(_) | ComponentError::OutOfMemory(_) | ComponentError::Unrecorded(_) => SlotError::transport(message),
    }
}

/// A role module's answer past `most` bytes, refused by one name whether the module is kept or run as a process.
/// `answered` is its length when the host knows it: a process's answer is cut where it passes the limit.
fn answer_too_large(label: &str, answered: Option<u64>, most: u64) -> SlotError {
    let said = answered.map_or_else(|| format!("more than {most} bytes"), |bytes| format!("{bytes} bytes"));
    let message = format!("{label} answered {said}; a role module's answer is at most {most} (the file cap LF_ROLE_FILE_MAX_BYTES as base64, and 64 KiB)");
    SlotError::refused(crate::role_contract::ROLE_ANSWER_TOO_LARGE, message)
}

/// One call to a module run as a process or at a URL. A role module's answer is read only up to the limit, so one past it
/// never reaches the host's memory whole.
async fn post(label: &str, base_url: &str, bearer: Option<&str>, auth: Option<&OutgoingAuth>, sending: Sending) -> Result<Js, SlotError> {
    let Sending { body, answer_most } = sending;
    let headers = crate::protocol::envelope_headers(crate::check::LOCAL_TENANT, bearer, auth).await.map_err(SlotError::transport)?;
    let posting = crate::module_transport::Posting { base_url, headers: &headers, body: body.into_bytes(), sent: &mut false, bound: answer_most };
    let answer = crate::module_transport::post_noting_sent(posting).await.map_err(|failure| match failure {
        crate::module_transport::Failure::OverTheBound { declared } => answer_too_large(label, declared, answer_most.unwrap_or_default()),
        other => SlotError::transport(format!("could not be reached at {base_url}: {}", String::from(other))),
    })?;
    if !(200..300).contains(&answer.status) {
        return Err(SlotError::transport(format!("answered HTTP {}", answer.status)));
    }
    answered(label, &answer.body)
}

/// The protocol's envelope: the result, or the module's own error.
pub(crate) fn answered(label: &str, body: &[u8]) -> Result<Js, SlotError> {
    let envelope = Js::parse(body).map_err(|e| SlotError::transport(format!("its answer is not JSON: {e}")))?;
    match envelope.get("ok") {
        Some(Js::Bool(true)) => Ok(envelope.get("result").cloned().unwrap_or(Js::Null)),
        Some(Js::Bool(false)) => {
            let error = envelope.get("error");
            let field = |k: &str| error.and_then(|e| e.get(k)).and_then(Js::as_str);
            Err(SlotError::of_the_module(
                field("code").unwrap_or(MODULE_ERROR_CODE),
                field("message").unwrap_or("no message").to_owned(),
                error.and_then(|e| e.get("data")).cloned(),
            ))
        }
        _ => Err(SlotError::transport(format!("{label} answered {}, not the protocol's envelope", crate::installed::shown(&envelope.to_json())))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "wasm")]
    #[test]
    fn a_read_cut_short_on_a_role_call_is_the_host_giving_up_not_a_module_not_reached() {
        use module_component::{ComponentError, CutKind, CutShort};
        let cut = ComponentError::ReadCutShort(CutShort { file: "a.csv".into(), reason: "the disk failed".into(), kind: CutKind::StoreFailed });
        let error = component_failure("the files module acme", cut);
        assert_eq!(error.decided(), Decided::HostGaveUp);
        assert!(error.host_gave_up());
        assert_eq!(error.code, UNANSWERED_CODE);
        assert_eq!(error.message, "the file \"a.csv\" was cut short while the files module acme read it: the disk failed");
        assert_eq!(component_failure("the files module acme", ComponentError::Crashed("trap".into())).decided(), Decided::Unreached);
    }

    /// A call that failed before the module was asked (refused as busy, out of time waiting for its turn, waiting
    /// when its copy stopped) is its own kind: not a module not reached, and not the host giving up on one it asked.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_call_that_was_never_sent_to_the_module_is_its_own_kind_of_failure() {
        use module_component::ComponentError;
        for failed in [ComponentError::Busy { running: 8, waiting: 32 }, ComponentError::WaitedOut(Duration::from_secs(3)), ComponentError::NotSent("listen-fire stopped this copy of the module".into())] {
            let error = component_failure("the files module acme", failed.clone());
            assert_eq!((error.decided(), error.code.as_str()), (Decided::NotSent, NOT_SENT_CODE), "{failed:?}");
            assert!(!error.host_gave_up(), "{failed:?}");
            assert!(error.stands_alone() && error.is_fault(), "{failed:?}");
            assert_eq!(error.message, crate::installed::shown(&failed.to_string()), "{failed:?}");
        }
    }

    #[test]
    fn a_call_past_its_time_fails_as_a_fault_and_the_module_is_left_alone_for_as_long() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let within = Duration::from_millis(40);
        let heeding = Within { limit: within, heeds_silence: true };
        let mut silent_until = None;
        let never = || std::future::pending::<Result<Js, SlotError>>();
        let started = Instant::now();
        let first = runtime.block_on(answer_within(never(), heeding, &mut silent_until)).unwrap_err();
        assert_eq!((first.code.as_str(), first.message.as_str()), (UNANSWERED_CODE, "did not answer within 40ms"));
        assert!(started.elapsed() >= within);

        let asked = Instant::now();
        let second = runtime.block_on(answer_within(never(), heeding, &mut silent_until)).unwrap_err();
        assert!(second.message.contains("so it was not asked"), "{second:?}");
        assert!(asked.elapsed() < within, "answered at once, however many calls one decision makes");

        std::thread::sleep(within);
        let answered = runtime.block_on(answer_within(std::future::ready(Ok(Js::Null)), heeding, &mut silent_until));
        assert_eq!(answered, Ok(Js::Null), "asked again once that time has passed");
    }

    #[test]
    fn a_call_that_must_be_asked_is_asked_in_the_quiet_and_still_ends_at_its_time() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let limit = Duration::from_millis(40);
        let mut silent_until = Some(Instant::now() + Duration::from_secs(60));
        let regardless = Within { limit, heeds_silence: false };
        let answered = runtime.block_on(answer_within(std::future::ready(Ok(Js::Null)), regardless, &mut silent_until));
        assert_eq!(answered, Ok(Js::Null), "reached the module although it was being left alone");
        let started = Instant::now();
        let hung = runtime.block_on(answer_within(std::future::pending::<Result<Js, SlotError>>(), regardless, &mut silent_until)).unwrap_err();
        assert_eq!(hung.message, "did not answer within 40ms", "waited its time, not refused");
        assert!(started.elapsed() >= limit);
    }

    #[cfg(feature = "serve")]
    /// A limiter module at a url that answers every request: its manifest, or `{}`.
    fn limiter_answering() -> String {
        answering(crate::slot_server::manifest("acme_limits", "limiter", &["limiter.open", "limiter.acquire", "limiter.release", "limiter.throttle"]))
    }

    #[cfg(feature = "serve")]
    /// A module at a url that answers every request: `manifest`, or `{}`.
    fn answering(manifest: Js) -> String {
        answering_padded(manifest, 0)
    }

    #[cfg(feature = "serve")]
    /// `answering`, a call that is not the manifest answered with a result of `padding` bytes of text.
    fn answering_padded(manifest: Js, padding: usize) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let manifest = manifest.clone();
                std::thread::spawn(move || {
                    let mut received = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let body = loop {
                        let n = stream.read(&mut chunk).unwrap_or(0);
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
                    let result = match request.get("method").and_then(Js::as_str) {
                        Some("manifest") => manifest,
                        _ if padding > 0 => Js::from(obj! { "padding" => Js::str(&"x".repeat(padding)) }),
                        _ => Js::from(Obj::new()),
                    };
                    let answer = Js::from(obj! { "ok" => Js::Bool(true), "result" => result }).to_json();
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len());
                });
            }
        });
        url
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_process_role_module_s_answer_past_the_limit_is_refused_by_name() {
        let process = |padding| ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(answering_padded(crate::slot_server::manifest("acme_limits", "limiter", &["limiter.open"]), padding)), auth_field: None, node: None, declares_models: false };
        let held = |padding, most| SlotClient::start("limiter", "acme_limits", &process(padding), &BTreeMap::new()).unwrap().answering_at_most(most).answering_within(Duration::from_secs(5));
        let refused = held(5_000, 1_000).call("limiter.open", Obj::new()).unwrap_err();
        assert_eq!(refused.code, crate::role_contract::ROLE_ANSWER_TOO_LARGE, "{refused:?}");
        assert!(refused.message.contains("an answer is at most 1000") || refused.message.contains("at most 1000"), "{refused:?}");
        let within = held(5_000, 100_000).call("limiter.open", Obj::new()).unwrap();
        assert_eq!(within.get("padding").and_then(Js::as_str).map(str::len), Some(5_000), "an answer under the limit is taken");
        let unheld = SlotClient::start("limiter", "acme_limits", &process(5_000), &BTreeMap::new()).unwrap().answering_within(Duration::from_secs(5));
        assert!(unheld.call("limiter.open", Obj::new()).is_ok(), "an answer under the limit a client is given by default is taken");
    }

    /// A client made the way production makes one: `SlotClient::start`, no limit set by the test.
    #[cfg(feature = "serve")]
    fn started_as_production_does(role: &str, padding: usize) -> SlotClient {
        let process = ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(answering_padded(crate::slot_server::manifest("acme_role", role, &[&format!("{role}.ask")]), padding)), auth_field: None, node: None, declares_models: false };
        SlotClient::start(role, "acme_role", &process, &BTreeMap::new()).unwrap().answering_within(Duration::from_secs(60))
    }

    /// The bytes of an answer with no padding: the rest of the envelope the module writes.
    #[cfg(feature = "serve")]
    fn envelope_without_padding() -> usize {
        Js::from(obj! { "ok" => Js::Bool(true), "result" => Js::from(obj! { "padding" => Js::str("") }) }).to_json().len()
    }

    #[cfg(feature = "serve")]
    fn a_process_answer_past_the_limit_is_refused_for(role: &str) {
        let past = crate::role_contract::answer_max_bytes() as usize + 1_000;
        let refused = started_as_production_does(role, past).call(&format!("{role}.ask"), Obj::new()).err().expect("an answer past the limit is refused");
        assert_eq!(refused.code, crate::role_contract::ROLE_ANSWER_TOO_LARGE, "{refused:?}");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_limiter_run_as_a_process_is_held_to_the_answer_limit_without_the_caller_asking() {
        a_process_answer_past_the_limit_is_refused_for("limiter");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_models_module_run_as_a_process_is_held_to_the_answer_limit_without_the_caller_asking() {
        a_process_answer_past_the_limit_is_refused_for("models");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_judge_run_as_a_process_is_held_to_the_answer_limit_without_the_caller_asking() {
        a_process_answer_past_the_limit_is_refused_for("judge");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn an_ocr_module_run_as_a_process_is_held_to_the_answer_limit_without_the_caller_asking() {
        a_process_answer_past_the_limit_is_refused_for("ocr");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_files_module_run_as_a_process_is_held_to_the_answer_limit_without_the_caller_asking() {
        a_process_answer_past_the_limit_is_refused_for("files");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_wake_module_run_as_a_process_is_held_to_the_answer_limit_without_the_caller_asking() {
        a_process_answer_past_the_limit_is_refused_for("wake");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_secrets_module_run_as_a_process_is_held_to_the_answer_limit_without_the_caller_asking() {
        a_process_answer_past_the_limit_is_refused_for("secrets");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_browser_module_run_as_a_process_is_held_to_the_answer_limit_without_the_caller_asking() {
        a_process_answer_past_the_limit_is_refused_for("browser");
    }

    // A guard, not a fix: these two passed before the limit was turned around, and must still pass after it.
    #[cfg(feature = "serve")]
    #[test]
    fn a_store_or_movements_module_run_as_a_process_is_read_past_the_answer_limit() {
        let past = crate::role_contract::answer_max_bytes() as usize + 1_000;
        for role in ["store", "movements"] {
            let taken = started_as_production_does(role, past).call(&format!("{role}.ask"), Obj::new()).ok().unwrap_or_else(|| panic!("{role}: an answer past the limit is read"));
            assert_eq!(taken.get("padding").and_then(Js::as_str).map(str::len), Some(past), "{role}");
        }
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_process_role_module_s_answer_exactly_at_the_limit_is_taken() {
        let exactly = crate::role_contract::answer_max_bytes() as usize - envelope_without_padding();
        let taken = started_as_production_does("files", exactly).call("files.ask", Obj::new()).ok().expect("an answer exactly at the limit is taken");
        assert_eq!(taken.get("padding").and_then(Js::as_str).map(str::len), Some(exactly));
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_process_role_module_s_manifest_past_the_limit_is_refused() {
        let past = crate::role_contract::answer_max_bytes() as usize + 1_000;
        let mut manifest = crate::slot_server::manifest("acme_role", "files", &["files.ask"]);
        if let Js::Obj(fields) = &mut manifest {
            fields.insert("padding".to_string(), Js::str(&"x".repeat(past)));
        }
        let process = ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(answering_padded(manifest, 0)), auth_field: None, node: None, declares_models: false };
        let refused = SlotClient::start("files", "acme_role", &process, &BTreeMap::new()).unwrap().answering_within(Duration::from_secs(60)).call("files.ask", Obj::new()).err().expect("a manifest past the limit is refused");
        assert_eq!(refused.code, crate::role_contract::ROLE_ANSWER_TOO_LARGE, "{refused:?}");
    }

    #[cfg(feature = "serve")]
    /// A session's open reads a slot's manifest on its thread while an external's start, on the
    /// same thread, calls the limiter and waits: the read it started is never driven again until
    /// that call is answered.
    #[test]
    fn a_call_is_answered_while_a_manifest_read_on_the_callers_thread_stands_still() {
        let process = ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(limiter_answering()), auth_field: None, node: None, declares_models: false };
        let client = SlotClient::start("limiter", "acme_limits", &process, &BTreeMap::new()).unwrap().answering_within(Duration::from_secs(5));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _entered = runtime.enter();
        let mut reading = std::pin::pin!(client.reached.manifest());
        let polled = std::future::Future::poll(reading.as_mut(), &mut std::task::Context::from_waker(std::task::Waker::noop()));
        assert!(polled.is_pending(), "the read is under way and left standing");

        let started = Instant::now();
        let opened = client.call("limiter.open", Obj::new());
        assert_eq!(opened, Ok(Js::from(Obj::new())), "answered, not left waiting on the read that stands still");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_settings_sent_to_a_module_leave_out_what_listen_fire_keeps_for_itself() {
        let fields: BTreeMap<String, String> = [("url", "postgres://h/db"), ("lf_tls_roots", "roots.pem"), ("lf_state_id", "state-1"), ("outgoing_token", "t")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        assert_eq!(sent(&fields).map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["url"]);
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn the_settings_a_kept_module_is_sent_leave_out_lf_tls_roots() {
        let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/role-probe/role-probe.wasm")).expect("the role probe is built");
        let ready = crate::installed::Ready { wasm: PathBuf::from("role-probe.wasm"), reaches: Vec::new(), reaches_any_host: None, address_field: None, capabilities: vec![crate::capabilities::Capability::Connect], checked: crate::installed::Checked { bytes, checksum: String::new() } };
        let kept = crate::kept_module::KeptModule::start(crate::kept_module::Keeping {
            written: "limiter=@acme/probe",
            ready,
            contract: crate::role_contract::runs(crate::core::Slot::Limiter).unwrap(),
            connecting: module_component::Connecting::Refused(crate::kept_module::LENDS_NO_CONNECTIONS.to_owned()),
            cache_dir: None,
            base_url_override: None,
            asking_models: module_component::AskingModels::Refused(crate::kept_module::MODELS_NOT_LENT.to_owned()),
            withholding: None,
        })
        .unwrap();
        let module = crate::module_name::ModuleName::parse("limiter=@acme/probe").unwrap();
        let fields: BTreeMap<String, String> = [("target", "tcp://127.0.0.1:9"), ("lf_tls_roots", "roots.pem")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let client = SlotClient::kept(KeptReaching { module: &module, slot: crate::core::Slot::Limiter, kept, fields: &fields, entry: crate::core::InstallEntry::Missing, lends: crate::core::Lends::Nothing, hosts: None }).unwrap();
        assert_eq!(client.settings().keys().map(String::as_str).collect::<Vec<_>>(), ["target"]);
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_role_modules_manifest_answer_that_is_not_an_object_is_refused_with_its_own_text() {
        let role = RoleStanding {
            written: "limiter=@acme/probe".into(),
            name: "@acme/probe".into(),
            slot: crate::core::Slot::Limiter,
            lends: crate::core::Lends::Nothing,
            fields: BTreeMap::new(),
            hosts: None,
            entry: crate::core::InstallEntry::Missing,
        };
        for (answer, what) in [("[]", "a list"), ("null", "null"), ("\"limiter\"", "a text"), ("3", "a number"), ("true", "true or false")] {
            let refused = role.accept(&Js::parse(answer.as_bytes()).unwrap()).unwrap_err();
            assert_eq!((refused.code.as_str(), refused.message.as_str()), (MANIFEST_REFUSED_CODE, format!("limiter=@acme/probe's manifest answer is {what}, not an object").as_str()));
        }
        let unnamed = role.accept(&Js::parse(br#"{"protocolVersion":2,"slot":"limiter"}"#).unwrap()).unwrap_err();
        assert_eq!(unnamed.message, "limiter=@acme/probe's manifest names the module (none), not @acme/probe");
        let forged = role.accept(&Js::parse(br#"{"protocolVersion":2,"slot":"limiter\u001b[2K"}"#).unwrap()).unwrap_err();
        assert_eq!(forged.message, "limiter=@acme/probe's manifest names the slot limiter\\u{1b}[2K, not limiter");
        let accepted = role.accept(&Js::parse(br#"{"protocolVersion":2,"slot":"limiter","name":"@acme/probe"}"#).unwrap()).unwrap();
        assert_eq!(accepted, (Vec::new(), None), "no settings and no credential declared is none");
    }

    /// The design's Google service account, its key `private_key`.
    #[cfg(feature = "wasm")]
    const GOOGLE: &str = r#"{ "name": "gsa", "kind": "jwtBearer",
      "fields": [{ "name": "client_email", "secret": false }, { "name": "private_key" }],
      "jwtBearer": { "key": "private_key", "algorithm": "RS256",
        "claims": { "iss": { "field": "client_email" }, "scope": { "text": "https://www.googleapis.com/auth/cloud-platform" } },
        "audience": "tokenAddress", "statementSeconds": 300,
        "tokenAddress": [{ "text": "https://oauth2.googleapis.com/token" }], "statementIn": "assertionForm",
        "answer": { "token": "access_token", "expiresIn": "expires_in", "keep": ["token_kind"] } } }"#;

    /// Shaped like a private key, and never one.
    const PEM: &str = "-----BEGIN PRIVATE KEY-----\nnot-a-key\n-----END PRIVATE KEY-----\n";

    /// The role probe kept as `limiter=@acme/probe`, its package listing Google's token host, under `fields`, with no install entry.
    #[cfg(feature = "wasm")]
    fn probe_under(fields: &[(&str, &str)], hosts: Option<crate::oauth2::PackageHosts>) -> SlotClient {
        probe_filled(fields, hosts, crate::core::InstallEntry::Missing)
    }

    /// `probe_under`, its token made from `entry`.
    #[cfg(feature = "wasm")]
    fn probe_filled(fields: &[(&str, &str)], hosts: Option<crate::oauth2::PackageHosts>, entry: crate::core::InstallEntry) -> SlotClient {
        let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/role-probe/role-probe.wasm")).expect("the role probe is built");
        let reaches = vec!["oauth2.googleapis.com".to_string()];
        let ready = crate::installed::Ready { wasm: PathBuf::from("role-probe.wasm"), reaches, reaches_any_host: None, address_field: None, capabilities: vec![crate::capabilities::Capability::Connect], checked: crate::installed::Checked { bytes, checksum: String::new() } };
        let kept = crate::kept_module::KeptModule::start(crate::kept_module::Keeping {
            written: "limiter=@acme/probe",
            ready,
            contract: crate::role_contract::runs(crate::core::Slot::Limiter).unwrap(),
            connecting: module_component::Connecting::Refused(crate::kept_module::LENDS_NO_CONNECTIONS.to_owned()),
            cache_dir: None,
            base_url_override: None,
            asking_models: module_component::AskingModels::Refused(crate::kept_module::MODELS_NOT_LENT.to_owned()),
            withholding: None,
        })
        .unwrap();
        let module = crate::module_name::ModuleName::parse("limiter=@acme/probe").unwrap();
        let fields: BTreeMap<String, String> = fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        SlotClient::kept(KeptReaching { module: &module, slot: crate::core::Slot::Limiter, kept, fields: &fields, entry, lends: crate::core::Lends::Nothing, hosts }).unwrap()
    }

    #[cfg(feature = "wasm")]
    fn google_hosts() -> Option<crate::oauth2::PackageHosts> {
        Some(crate::oauth2::PackageHosts { hosts: vec!["oauth2.googleapis.com".into()], any_host: false, address_field: None })
    }

    #[cfg(feature = "wasm")]
    fn names(answer: Js) -> Vec<String> {
        let mut names: Vec<String> = answer.as_array().unwrap_or_default().iter().filter_map(Js::as_str).map(str::to_string).collect();
        names.sort();
        names
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_role_module_declares_a_credential_in_its_manifest() {
        let credentials = format!("[{GOOGLE}]");
        let client = probe_under(&[("credentials", &credentials)], google_hosts());
        client.declared_settings().unwrap();
        let credential = client.reached.standing.accepted.get().and_then(|accepted| accepted.credential.clone()).expect("the credential is held");
        assert_eq!(credential.name, "gsa");
        assert_eq!(credential.jwt_bearer().map(|jwt| jwt.key.as_str()), Some("private_key"));

        let none = probe_under(&[], google_hosts());
        none.declared_settings().unwrap();
        assert!(none.reached.standing.accepted.get().is_some_and(|accepted| accepted.credential.is_none()), "a module that declares none holds none");

        let two = format!("[{GOOGLE}, {}]", GOOGLE.replacen("\"gsa\"", "\"other\"", 1));
        let refused = probe_under(&[("credentials", &two)], google_hosts()).declared_settings().unwrap_err();
        assert!(refused.contains("limiter=@acme/probe's manifest declares 2 credentials; a module that fills a role declares at most one, which its install fills"), "{refused}");

        let unheld = probe_under(&[("credentials", &credentials)], None).declared_settings().unwrap_err();
        assert!(unheld.contains("CREDENTIAL_DECLARATION_REFUSED: module \"limiter=@acme/probe\": credentials.kind: listen-fire was given no list of the hosts @acme/probe reaches"), "{unheld}");

        let elsewhere = Some(crate::oauth2::PackageHosts { hosts: vec!["vendor.example".into()], any_host: false, address_field: None });
        let off_list = probe_under(&[("credentials", &credentials)], elsewhere).declared_settings().unwrap_err();
        assert!(off_list.contains("credentials.jwtBearer.tokenAddress: oauth2.googleapis.com is not among the hosts @acme/probe lists"), "{off_list}");
    }

    #[test]
    fn a_process_role_modules_first_call_carries_no_setting_when_the_install_holds_a_key() {
        let process = ProcessModule { command: vec!["node".into(), "module.js".into()], dir: PathBuf::from("."), url: None, auth_field: None, env: BTreeMap::new(), node: None, declares_models: false };
        let first = |fields: &[(&str, &str)]| {
            let fields: BTreeMap<String, String> = fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            let client = SlotClient::start("limiter", "probe", &process, &fields).unwrap();
            let body = Js::parse(client.reached.standing.manifest_body.as_bytes()).unwrap();
            let mut sent: Vec<String> = match body.get("settings") {
                Some(Js::Obj(settings)) => settings.keys().cloned().collect(),
                _ => Vec::new(),
            };
            sent.sort();
            sent
        };
        assert_eq!(first(&[("other", "plain")]), ["other"], "an install that holds no key is sent its settings as before");
        assert!(first(&[("other", "plain"), ("service_account_key", PEM)]).is_empty(), "a value shaped like a key");
        // A name no shape test matches: only the stored name can keep it out.
        assert!(first(&[("other", "plain"), ("private_key", "not-shaped-like-one"), ("lf_token_key_field", "private_key")]).is_empty(), "the stored key field name");
    }

    #[test]
    fn a_process_role_module_is_sent_every_setting_of_its_install_after_its_first_call() {
        let process = ProcessModule { command: vec!["node".into(), "module.js".into()], dir: PathBuf::from("."), url: None, auth_field: Some("server_secret".into()), env: BTreeMap::new(), node: None, declares_models: false };
        let fields: BTreeMap<String, String> =
            [("model", "m"), ("region", "eu"), ("project", "p"), ("server_secret", "proves-listen-fire"), ("outgoing_token", "held-back"), ("credentials", "named like a declaration")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        let client = SlotClient::start("ocr", "probe", &process, &fields).unwrap();
        let sent: Vec<String> = client.settings().keys().cloned().collect();
        assert_eq!(sent, ["credentials", "model", "project", "region"], "the install's own proof and outgoing auth are the only fields held back");
        let first: Vec<String> = match Js::parse(client.reached.standing.manifest_body.as_bytes()).unwrap().get("settings") {
            Some(Js::Obj(settings)) => settings.keys().cloned().collect(),
            _ => Vec::new(),
        };
        assert_eq!(first, sent, "the first call asks with the same settings when no key is held");
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_role_module_that_declares_a_credential_of_another_kind_is_refused_by_name() {
        let hosts = google_hosts();
        let static_kind = r#"[{ "name": "key", "kind": "static", "fields": [{ "name": "api_key" }] }]"#;
        let refused = probe_under(&[("credentials", static_kind)], hosts).declared_settings().unwrap_err();
        assert!(refused.contains("limiter=@acme/probe's manifest declares the credential \"key\" of kind static; only jwtBearer is offered to a role module in this release"), "{refused}");
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_role_modules_settings_never_carry_the_key_or_token() {
        let credentials = format!("[{GOOGLE}]");
        let host_fields = [
            ("lf_token_declaration", "digest"),
            ("lf_token_key_field", "private_key"),
            ("lf_token_kept_fields", "[\"token_kind\"]"),
            ("lf_token_attempted_at", "2026-12-20T00:00:00Z"),
            ("lf_token_last_failure", "refused"),
        ];
        let entry = [("credentials", credentials.as_str()), ("client_email", "robot@example.test"), ("private_key", PEM), ("access_token", "the-token"), ("expires_at", "2026-12-20T01:00:00Z"), ("token_kind", "Bearer"), ("other", "plain")];
        let pinned: Vec<(&str, &str)> = entry.iter().copied().chain(host_fields).collect();
        // Pinned, the stored names hold from the first call; unpinned, the declaration's do from the second, and
        // the first leaves out the value shaped like a key and the token fields. The kept answer field's name
        // (`token_kind`) is known at the first call only from the pin.
        let stray = [("lf_token_something_else", "x"), ("LF_Token_Other", "y")];
        let unpinned: Vec<(&str, &str)> = entry.iter().copied().chain(stray).collect();
        for (fields, first) in [(&pinned[..], vec!["client_email", "credentials", "other"]), (&unpinned[..], vec!["client_email", "credentials", "other", "token_kind"])] {
            // The settings alone are under test: as while connect sets the module up, no token is made.
            let client = probe_filled(fields, google_hosts(), crate::core::InstallEntry::BeingWritten);
            let every = names(client.call("probe.settings", Obj::new()).unwrap());
            assert_eq!(every, ["client_email", "credentials", "other"], "a call after the first");
            assert_eq!(names(client.call("probe.manifest_settings", Obj::new()).unwrap()), first, "the first call, which asks what it declares");
            assert_eq!(names(client.call("probe.settings", Obj::new()).unwrap()), every, "every call");
            assert!(!client.settings().keys().any(|name| name == "private_key"), "nor what a slot passes on as its open's settings");
        }
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_stored_key_name_leaves_a_key_the_shape_test_would_miss_out_of_the_first_call() {
        let credentials = format!("[{GOOGLE}]");
        let entry = [
            ("credentials", credentials.as_str()),
            ("client_email", "robot@example.test"),
            // Not shaped like a key: only the name the pin stored can keep it out.
            ("private_key", "an-opaque-secret"),
            ("lf_token_key_field", "private_key"),
            ("access_token", "the-token"),
            ("expires_at", "2026-12-20T01:00:00Z"),
            ("other", "plain"),
        ];
        let client = probe_filled(&entry, google_hosts(), crate::core::InstallEntry::BeingWritten);
        assert_eq!(names(client.call("probe.manifest_settings", Obj::new()).unwrap()), ["client_email", "credentials", "other"], "the first call");
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_declared_key_field_and_a_different_stored_one_are_both_withheld_after_the_first_call() {
        let credentials = format!("[{GOOGLE}]");
        let entry = [
            ("credentials", credentials.as_str()),
            ("client_email", "robot@example.test"),
            ("private_key", "an-opaque-secret"),
            ("older_key", "another-opaque-secret"),
            ("lf_token_key_field", "older_key"),
            ("other", "plain"),
        ];
        let client = probe_filled(&entry, google_hosts(), crate::core::InstallEntry::BeingWritten);
        client.declared_settings().unwrap();
        assert_eq!(names(client.call("probe.settings", Obj::new()).unwrap()), ["client_email", "credentials", "other"]);
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn what_a_slot_passes_on_as_its_opens_settings_holds_no_key_token_or_host_field() {
        let credentials = format!("[{GOOGLE}]");
        let entry = [
            ("credentials", credentials.as_str()),
            ("client_email", "robot@example.test"),
            ("private_key", "an-opaque-secret"),
            ("lf_token_key_field", "private_key"),
            ("lf_token_declaration", "digest"),
            ("access_token", "the-token"),
            ("expires_at", "2026-12-20T01:00:00Z"),
            ("other", "plain"),
        ];
        let client = probe_filled(&entry, google_hosts(), crate::core::InstallEntry::BeingWritten);
        let passed_on: Vec<String> = client.settings().keys().cloned().collect();
        assert_eq!(passed_on, ["client_email", "credentials", "other"]);
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_role_module_gets_no_token_from_a_declaration_that_was_never_approved_or_was_approved_for_another() {
        use crate::jwt_bearer::fake::{Reply, token_address};
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let answer = r#"{"access_token":"ya29.made","expires_in":3599,"token_kind":"Bearer"}"#;
            let (port, seen) = token_address(vec![Reply::Answer { status: 200, body: answer.into() }]).await;
            let at = format!("http://127.0.0.1:{port}/token");
            let pinned = token_install(&at, &[]);
            let never: Vec<(String, String)> = pinned.iter().filter(|(name, _)| name != "lf_token_declaration").cloned().collect();
            let another: Vec<(String, String)> = pinned.iter().map(|(name, value)| (name.clone(), if name == "lf_token_declaration" { "0".repeat(64) } else { value.clone() })).collect();
            for fields in [never, another] {
                let client = probe_filled(&pairs(&fields), google_hosts(), crate::core::InstallEntry::Held(install_entry(&pairs(&fields))));
                let refused = client.call_awaited("probe.credential", Obj::new()).await.unwrap_err();
                assert!(refused.message.contains("TOKEN_DECLARATION_CHANGED"), "{}", refused.message);
                assert!(seen.borrow().is_empty(), "no exchange was made");
            }
        });
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_role_entry_whose_token_fields_come_from_the_environment_is_refused_as_an_adapters_is() {
        let fields = token_install("http://127.0.0.1:9/token", &[("access_token", "from-the-environment")]);
        let mut entry = install_entry(&pairs(&fields));
        entry.origin.env_fields.insert("access_token".into());
        let name = entry.name.to_uppercase();
        let client = probe_filled(&pairs(&fields), google_hosts(), crate::core::InstallEntry::Held(entry));
        let refused = client.call("probe.credential", Obj::new()).unwrap_err();
        assert!(refused.message.contains(&format!("is a jwtBearer credential; listen-fire makes its token, so LF_SECRET__{name}__ACCESS_TOKEN is refused")), "{}", refused.message);
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_private_key_in_a_field_other_than_the_key_fails_the_call_with_private_key_in_field() {
        let credentials = format!("[{GOOGLE}]");
        let client = probe_under(&[("credentials", &credentials), ("private_key", PEM), ("lf_token_key_field", "private_key"), ("note", PEM)], google_hosts());
        let refused = client.call("probe.settings", Obj::new()).unwrap_err();
        assert_eq!(refused.code, crate::credential_calls::PRIVATE_KEY_IN_FIELD);
        assert_eq!(refused.message, "PRIVATE_KEY_IN_FIELD: the field note holds a private key; limiter=@acme/probe is sent every field but private_key");
        assert!(!refused.message.contains("not-a-key"), "the value is never said");
        assert_eq!(client.call("probe.state", Obj::new()).unwrap_err().code, crate::credential_calls::PRIVATE_KEY_IN_FIELD, "no later call goes either");
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_role_entry_from_the_environment_never_connected_with_a_private_key_fails_the_call() {
        // No pin, no stored names: only the declaration says which field is the key.
        let credentials = format!("[{GOOGLE}]");
        let client = probe_under(&[("credentials", &credentials), ("private_key", PEM), ("client_email", PEM)], google_hosts());
        let refused = client.call("probe.settings", Obj::new()).unwrap_err();
        assert_eq!(refused.message, "PRIVATE_KEY_IN_FIELD: the field client_email holds a private key; limiter=@acme/probe is sent every field but private_key");
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_role_module_that_declares_no_jwt_bearer_credential_still_receives_a_setting_shaped_like_a_private_key() {
        // The older role modules that sign with a Google key themselves hold it as a setting, and declare no credential.
        let client = probe_under(&[("service_account_key", PEM), ("other", "plain")], google_hosts());
        assert_eq!(names(client.call("probe.settings", Obj::new()).unwrap()), ["other", "service_account_key"]);
        assert_eq!(names(client.call("probe.manifest_settings", Obj::new()).unwrap()), ["other"], "the first call, before anything declared is known, is sent none");
        let fields: BTreeMap<String, String> = [("service_account_key", PEM)].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        assert_eq!(sent(&fields).count(), 1, "a role module served as its own process is sent it as before");
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn connect_names_each_setting_the_first_call_leaves_out_for_its_shape_and_never_its_value() {
        let fields: BTreeMap<String, String> =
            [("service_account_key", PEM), ("private_key", PEM), ("lf_token_key_field", "private_key"), ("other", "plain")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let lines = left_out_at_first_call("limiter=@acme/probe", &fields);
        assert_eq!(lines, ["limiter=@acme/probe's first call, which asks what it declares, is not sent the setting service_account_key: its value is shaped like a private key"]);
        assert!(!lines.concat().contains("not-a-key"));
    }

    /// The probe's install entry under a name of its own, so no attempt of another test stands in its gap.
    #[cfg(feature = "wasm")]
    fn install_entry(fields: &[(&str, &str)]) -> crate::secrets::Credential {
        crate::secrets::Credential {
            name: format!("limiter_probe_{}", uuid::Uuid::new_v4().simple()),
            external: "limiter=@acme/probe".into(),
            binding: crate::secrets::Binding::Install,
            fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            origin: crate::secrets::Origin::default(),
        }
    }

    /// The probe's install fields declaring GOOGLE: its key, the operator's token address `at`, the pin connect
    /// writes for them, and `more`.
    #[cfg(feature = "wasm")]
    fn token_install(at: &str, more: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut declaration = crate::oauth2::declarations_of(&Js::parse(format!("{{\"credentials\": [{GOOGLE}]}}").as_bytes()).unwrap()).unwrap().remove(0);
        let crate::oauth2::DeclarationKind::JwtBearer(jwt) = &mut declaration.kind else { panic!("GOOGLE is a jwtBearer credential") };
        crate::oauth2::token_address_override("limiter=@acme/probe", jwt, at).unwrap();
        let module = crate::module_name::ModuleName::parse("limiter=@acme/probe").unwrap();
        let pin = crate::token_pin::pin_for_role(&declaration, &module).unwrap();
        let key = crate::jwt_bearer::fake::key("pkcs8_2048.pem");
        let mut fields: Vec<(String, String)> = [("credentials", format!("[{GOOGLE}]")), ("client_email", "robot@example.test".into()), ("private_key", key), ("oauth_token_url", at.into())]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        fields.extend(pin.fields());
        fields.extend(more.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        fields
    }

    #[cfg(feature = "wasm")]
    fn pairs(fields: &[(String, String)]) -> Vec<(&str, &str)> {
        fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_kept_role_module_sees_a_new_token_after_expiry() {
        use crate::jwt_bearer::fake::{Reply, token_address};
        use crate::secrets_family::{iso_instant, now_ms};
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let answer = r#"{"access_token":"ya29.made","expires_in":3599,"token_kind":"Bearer"}"#;
            let (port, seen) = token_address(vec![Reply::Answer { status: 200, body: answer.into() }]).await;
            let at = format!("http://127.0.0.1:{port}/token");
            let ended = iso_instant(now_ms() - 1_000);
            let fields = token_install(&at, &[("access_token", "ya29.held"), ("expires_at", &ended)]);
            let client = probe_filled(&pairs(&fields), google_hosts(), crate::core::InstallEntry::Held(install_entry(&pairs(&fields))));
            let first = client.call_awaited("probe.credential", Obj::new()).await.unwrap();
            assert_eq!(first.get("token").and_then(Js::as_str), Some("ya29.made"), "the token held had ended, so the host made a new one");
            assert_eq!(seen.borrow().len(), 1);
            assert_eq!(names(first.get("fields").cloned().unwrap()), ["access_token", "client_email", "expires_at", "token_kind"], "never the key");
            let again = client.call_awaited("probe.credential", Obj::new()).await.unwrap();
            assert_eq!(again.get("token").and_then(Js::as_str), Some("ya29.made"));
            assert_eq!(seen.borrow().len(), 1, "a token made is kept: the next call makes no other");
            let settings = names(client.call_awaited("probe.settings", Obj::new()).await.unwrap());
            assert!(!settings.iter().any(|name| ["access_token", "private_key", "token_kind"].contains(&name.as_str())), "{settings:?}");
            assert!(!first.to_json().contains("PRIVATE KEY") && !again.to_json().contains("PRIVATE KEY"));

            // A token that has not ended is the one sent.
            let ends = iso_instant(now_ms() + 600_000);
            let fields = token_install(&at, &[("access_token", "ya29.held"), ("expires_at", &ends)]);
            let holding = probe_filled(&pairs(&fields), google_hosts(), crate::core::InstallEntry::Held(install_entry(&pairs(&fields))));
            let held = holding.call_awaited("probe.credential", Obj::new()).await.unwrap();
            assert_eq!(held.get("token").and_then(Js::as_str), Some("ya29.held"));
            assert_eq!(seen.borrow().len(), 1);
        });
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_role_modules_token_is_made_only_from_its_install_entry_and_connect_makes_none_before_it_writes_it() {
        let fields = token_install("http://127.0.0.1:9/token", &[]);
        let missing = probe_filled(&pairs(&fields), google_hosts(), crate::core::InstallEntry::Missing);
        let refused = missing.call("probe.credential", Obj::new()).unwrap_err();
        assert_eq!(refused.message, "limiter=@acme/probe declares a jwtBearer credential, and no install entry fills it: run listen-fire connect limiter=@acme/probe");
        let setting_up = probe_filled(&pairs(&fields), google_hosts(), crate::core::InstallEntry::BeingWritten);
        let sent = setting_up.call("probe.credential", Obj::new()).unwrap();
        assert_eq!((sent.get("fields").cloned(), sent.get("token").cloned()), (Some(Js::Arr(Vec::new())), Some(Js::Null)), "no credential, and no token made");
    }

    /// A secrets file holding the probe's install entry `fields` under a name of its own, installed as this
    /// thread's store; the entry as loaded from it, and the file.
    #[cfg(feature = "wasm")]
    fn stored_install(fields: &[(String, String)]) -> (crate::secrets::Credential, PathBuf) {
        let name = format!("limiter_probe_{}", uuid::Uuid::new_v4().simple());
        let dir = std::env::temp_dir().join(format!("lf-role-token-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secrets.yaml");
        let lines: String = fields.iter().map(|(field, value)| format!("  {field}: {}\n", serde_json::to_string(value).unwrap())).collect();
        crate::secret_stores::write_staged(&path, &name, &format!("{name}:\n  module: \"limiter=@acme/probe\"\n{lines}")).unwrap();
        crate::secrets_slot::install(std::sync::Arc::new(crate::secrets_slot::FileSecretsModule::at(&path).unwrap()));
        let origin = crate::secrets::Origin { slot_ref: Some(name.clone()), env_fields: Default::default() };
        let entry = crate::secrets::Credential { name, external: "limiter=@acme/probe".into(), binding: crate::secrets::Binding::Install, fields: fields.iter().cloned().collect(), origin };
        (entry, path)
    }

    #[cfg(feature = "wasm")]
    fn stored_fields(path: &std::path::Path, name: &str) -> BTreeMap<String, String> {
        use crate::secrets_family::SecretsBackend;
        crate::secrets_slot::FileSecretsModule::at(path).unwrap().resolve(name).unwrap().unwrap().fields
    }

    /// A role module's calls are made on its client's own thread; the token made there is written back to the
    /// install entry in the secrets file of the thread that asked, and a client reached afterwards (as a later run
    /// or another process would) reads it from there and makes no exchange of its own.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_role_modules_token_is_written_back_to_its_install_entry_and_read_by_the_next_client() {
        use crate::jwt_bearer::fake::{Reply, token_address};
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let answer = r#"{"access_token":"ya29.made","expires_in":3599,"token_kind":"Bearer"}"#;
            let (port, seen) = token_address(vec![Reply::Answer { status: 200, body: answer.into() }]).await;
            let fields = token_install(&format!("http://127.0.0.1:{port}/token"), &[]);
            let (entry, path) = stored_install(&fields);
            let first = probe_filled(&pairs(&fields), google_hosts(), crate::core::InstallEntry::Held(entry.clone()));
            let made = first.call_awaited("probe.credential", Obj::new()).await.unwrap();
            assert_eq!(made.get("token").and_then(Js::as_str), Some("ya29.made"));
            let stored = stored_fields(&path, &entry.name);
            assert_eq!(stored.get("access_token").map(String::as_str), Some("ya29.made"), "the token is kept on the install entry");
            for field in ["expires_at", crate::oauth2::TOKEN_ATTEMPTED_AT_FIELD, "token_kind"] {
                assert!(stored.get(field).is_some_and(|value| !value.is_empty()), "{field} is kept on the install entry: {:?}", stored.keys().collect::<Vec<_>>());
            }
            let next = probe_filled(&pairs(&fields), google_hosts(), crate::core::InstallEntry::Held(entry.clone()));
            let read = next.call_awaited("probe.credential", Obj::new()).await.unwrap();
            assert_eq!(read.get("token").and_then(Js::as_str), Some("ya29.made"));
            assert_eq!(seen.borrow().len(), 1, "the next client reads the kept token and makes no exchange");
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        });
    }

    /// Calls to a kept role module made at once from several threads (two clients' own, and the caller's for an
    /// awaited call) wait for the one exchange in flight and use its token.
    #[cfg(feature = "wasm")]
    #[test]
    fn calls_at_once_from_several_threads_make_one_exchange_and_share_its_token() {
        use crate::jwt_bearer::fake::{Reply, token_address};
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let answer = r#"{"access_token":"ya29.once","expires_in":3599,"token_kind":"Bearer"}"#;
            // The answer is held so every other caller reaches the entry while the exchange is still in flight.
            let (port, seen) = token_address(vec![Reply::Later { ms: 700, status: 200, body: answer.into() }]).await;
            let fields = token_install(&format!("http://127.0.0.1:{port}/token"), &[]);
            let (entry, path) = stored_install(&fields);
            let one = probe_filled(&pairs(&fields), google_hosts(), crate::core::InstallEntry::Held(entry.clone()));
            let two = probe_filled(&pairs(&fields), google_hosts(), crate::core::InstallEntry::Held(entry.clone()));
            let (a, b, c, d) = tokio::join!(
                one.call_awaited("probe.credential", Obj::new()),
                two.call_awaited("probe.credential", Obj::new()),
                one.call_async_coded("probe.credential", Obj::new()),
                two.call_async_coded("probe.credential", Obj::new()),
            );
            for answered in [a, b, c, d] {
                assert_eq!(answered.unwrap().get("token").and_then(Js::as_str), Some("ya29.once"));
            }
            assert_eq!(seen.borrow().len(), 1, "one exchange in flight per entry; the other callers use its token");
            assert_eq!(stored_fields(&path, &entry.name).get("access_token").map(String::as_str), Some("ya29.once"));
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        });
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_role_module_served_as_its_own_process_that_declares_a_jwt_bearer_credential_is_refused_by_name() {
        let mut manifest = crate::slot_server::manifest("acme_limits", "limiter", &["limiter.open"]);
        if let Js::Obj(members) = &mut manifest {
            members.insert("credentials".into(), Js::parse(format!("[{}]", GOOGLE_FOR_A_PROCESS).as_bytes()).unwrap());
        }
        let process = ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(answering(manifest)), auth_field: None, node: None, declares_models: false };
        let client = SlotClient::start("limiter", "acme_limits", &process, &BTreeMap::new()).unwrap();
        let refused = client.call("limiter.open", Obj::new()).unwrap_err();
        assert_eq!(refused.code, crate::oauth2::DECLARATION_REFUSED);
        assert!(
            refused.message.ends_with("CREDENTIAL_DECLARATION_REFUSED: module \"acme_limits\": a role module served as its own process cannot declare a jwtBearer credential; listen-fire makes that token only for a role module that runs as WebAssembly"),
            "{}",
            refused.message
        );
        // The older role modules served as processes declare none, and are reached as before.
        let plain = ProcessModule { url: Some(limiter_answering()), ..process };
        assert_eq!(SlotClient::start("limiter", "acme_limits", &plain, &BTreeMap::new()).unwrap().call("limiter.open", Obj::new()), Ok(Js::from(Obj::new())));
    }

    /// A `jwtBearer` declaration, whatever else holds of it: a process's manifest is refused for its kind alone.
    #[cfg(feature = "serve")]
    const GOOGLE_FOR_A_PROCESS: &str = r#"{ "name": "gsa", "kind": "jwtBearer", "fields": [{ "name": "private_key" }] }"#;

    #[test]
    fn every_slot_request_carries_the_release_that_sent_it() {
        let body = Js::parse(request_body("list", Obj::new(), &Obj::new()).as_bytes()).unwrap();
        assert_eq!(body.get("hostRelease").and_then(Js::as_str), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(body.get("method").and_then(Js::as_str), Some("list"));
    }
}
