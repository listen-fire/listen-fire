//! One protocol call to an external under a credential, as the hosted
//! engine's RemoteAdapter makes it:
//!
//! - An external whose manifest declares a credential is sent it on each call
//!   (the request's `credential`): only the fields the declaration names (and
//!   an `oauth2` one's tokens), and only over HTTPS or to a loopback address.
//!   It is refreshed by the host from the declaration (the standard OAuth 2
//!   grant at its token URL), or by the module's own `refreshCredential` when
//!   it lists one; a `credentialUpdate` it answers — on a failed answer too —
//!   is written back to the credential it was sent.
//! - Otherwise a credential holding `refresh_token` and `token_url` is
//!   refreshed by listen-fire's own convention (the client in the form body).
//!
//! Either way the refresh runs before a call whose token expires within 30 s,
//! and once more when the call answers `unauthorized`, through the
//! credential's secrets family; the call's bearer secret is read as the
//! credential stands after it.

use serde_json::json;

use crate::externals::{External, Reached};
use crate::json::Js;
use crate::oauth2::{ClientApp, ClientAuth, Declaration, Withheld, accepted_fields, client_from_fields, declared_fields, refresh_grant};
use crate::limiter::{Caller, Held, ModuleLimits};
use crate::limits_door::Ticket;
#[cfg(feature = "wasm")]
use crate::protocol::Module;
use crate::protocol::{Answered, CREDENTIAL_REFUSED_CODE, Call, Carried, RpcError, post_rpc_carrying};
use crate::remote::CallFailure;
use crate::secret_stores::{current_fields, secrets_of};
use crate::secrets::{Binding, Credential, Credentials, install_of};
use crate::secrets_family::{Fields, LocalFuture, Record, RefreshFailure, Refresher, SecretError, SecretsFamily, with_secret};

/// Where a call goes, and what the external's manifest declared (nothing yet
/// for the manifest call itself).
pub struct Target<'a> {
    pub external: &'a External,
    pub reached: &'a Reached,
    pub declarations: &'a [Declaration],
    pub methods: &'a [String],
    /// The settings the manifest declares, by name.
    pub settings: &'a [String],
    /// The limits the manifest declares (crate::limiter).
    pub limits: &'a ModuleLimits,
    /// Where the install's inbound requests reach the module, when it takes
    /// any and the host has a door for them (`RunningExternal::inbound_url`).
    pub inbound_url: Option<&'a str>,
    /// A served module's `lf.addressField` (`RunningExternal::served_address_field`): a component's is its reach's.
    pub served_address_field: Option<&'a str>,
}

#[derive(Debug)]
pub enum SendError {
    /// Refused before anything was sent.
    Before(String),
    Secret(SecretError),
    Rpc(RpcError),
    /// The run has made as many requests to outside systems as it may (crate::run_requests); `sent`: a request
    /// of the call went out before the limit stopped it.
    RequestLimit { message: String, sent: bool },
}

impl From<SecretError> for SendError {
    fn from(error: SecretError) -> SendError {
        SendError::Secret(error)
    }
}

impl From<SendError> for String {
    fn from(error: SendError) -> String {
        match error {
            SendError::Before(message) | SendError::RequestLimit { message, .. } => message,
            SendError::Secret(error) => error.message(),
            SendError::Rpc(error) => error.message(),
        }
    }
}

impl From<SendError> for CallFailure {
    fn from(error: SendError) -> CallFailure {
        match error {
            SendError::Before(message) => CallFailure::Adapter { message, name: None, status: None, code: None, refusal: None, unanswered: false },
            // Refused as it stood and not refreshed: the module said the vendor
            // refused the credential, so the call was refused, not applied.
            SendError::Secret(error @ SecretError::RefusedUnrefreshed { .. }) => {
                CallFailure::Adapter { message: error.message(), name: Some(error.name().to_string()), status: None, code: Some(CREDENTIAL_REFUSED_CODE.to_string()), refusal: None, unanswered: false }
            }
            SendError::Secret(error) => CallFailure::Adapter { message: error.message(), name: Some(error.name().to_string()), status: None, code: None, refusal: None, unanswered: false },
            SendError::Rpc(error) => error.into(),
            SendError::RequestLimit { message, sent } => CallFailure::RequestLimit { message, sent },
        }
    }
}

pub struct Sending<'a> {
    pub tenant: &'a str,
    pub method: &'a str,
    pub cache_scope_id: &'a str,
    pub params: serde_json::Value,
    /// The construction's position args, sent as the request's `settings`.
    pub settings: Option<serde_json::Value>,
    /// Which module call this is, under the module test kit only (`protocol::kit_call_label`).
    pub kit_label: Option<String>,
    /// Where the call is made, which decides what module state it is lent.
    pub origin: CallOrigin<'a>,
}

/// Where a call to a module is made. Module state is lent by this as well as
/// by the method: what a call carries while an arrival is judged came from
/// outside, so a stranger must not be able to cause a write with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallOrigin<'a> {
    /// Inside a run of the session that holds the file store.
    Run(InRun<'a>),
    /// While an inbound request, a replayed delivery or a poll's answer is
    /// judged, before any run exists.
    Arrival,
    /// By a command, outside any run and any arrival (`check`, `connect`, a
    /// read of a walk's positions). It carries the module state store of the
    /// command that sends the call, if that command opened one.
    Command(StateOf<'a>),
}

/// A run's calls: the run's id and the file store and module state store of the session the run
/// belongs to. The stores travel with the call from the session, so two sessions in one process
/// never share one.
#[derive(Clone, Copy)]
pub struct InRun<'a> {
    pub id: &'a str,
    pub documents: &'a std::sync::Arc<crate::documents::Documents>,
    pub state: StateOf<'a>,
    /// What the run's requests to outside systems are counted against: every call made inside a run is.
    pub requests: &'a std::sync::Arc<crate::run_requests::RunRequests>,
    /// The record of one call's own requests, which `send` gives each call it makes; none on the run's way in.
    pub call: Option<&'a std::sync::Arc<crate::run_requests::CallRequests>>,
}

impl std::fmt::Debug for InRun<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InRun").field("id", &self.id).finish_non_exhaustive()
    }
}

impl PartialEq for InRun<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && std::sync::Arc::ptr_eq(self.documents, other.documents) && self.state == other.state && std::sync::Arc::ptr_eq(self.requests, other.requests)
            && match (self.call, other.call) {
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Eq for InRun<'_> {}

/// The module state store: only a build with WebAssembly modules has one (`module_state`). Without
/// that feature the type has no values, so a call is never lent state.
#[cfg(feature = "wasm")]
pub use crate::module_state::ModuleStateStore as StateStore;
#[cfg(not(feature = "wasm"))]
pub enum StateStore {}

/// The module state store of the command or session that sends a call, if it opened one. A call
/// that carries none is lent no module state, by name; it never reaches for another's store.
#[derive(Clone, Copy, Default)]
pub struct StateOf<'a>(Option<&'a std::sync::Arc<StateStore>>);

impl<'a> StateOf<'a> {
    pub fn of(store: Option<&'a std::sync::Arc<StateStore>>) -> StateOf<'a> {
        StateOf(store)
    }

    pub fn none() -> StateOf<'a> {
        StateOf(None)
    }

    pub fn store(self) -> Option<&'a std::sync::Arc<StateStore>> {
        self.0
    }
}

impl std::fmt::Debug for StateOf<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("StateOf").field(&self.0.is_some()).finish()
    }
}

impl PartialEq for StateOf<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self.0, other.0) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

impl Eq for StateOf<'_> {}

#[cfg(test)]
impl CallOrigin<'static> {
    /// A run whose session holds a store of its own in the temp folder; for tests of a table's rows.
    pub fn run_for_test(id: &'static str) -> CallOrigin<'static> {
        let documents: &'static std::sync::Arc<crate::documents::Documents> = Box::leak(Box::new(std::sync::Arc::new(crate::documents::Documents::new(&std::env::temp_dir().join("lf-call-origin-test")))));
        CallOrigin::Run(InRun { id, documents, state: StateOf::none(), requests: crate::run_requests::RunRequests::for_test(), call: None })
    }
}

impl<'a> CallOrigin<'a> {
    /// The run's count of requests, for a call made inside a run; none outside one, where nothing is charged.
    pub fn run_requests(self) -> Option<&'a std::sync::Arc<crate::run_requests::RunRequests>> {
        match self {
            CallOrigin::Run(in_run) => Some(in_run.requests),
            CallOrigin::Arrival | CallOrigin::Command(_) => None,
        }
    }

    /// The record of this call's own requests, for a call `send` makes inside a run.
    fn call_requests(self) -> Option<&'a std::sync::Arc<crate::run_requests::CallRequests>> {
        match self {
            CallOrigin::Run(in_run) => in_run.call,
            CallOrigin::Arrival | CallOrigin::Command(_) => None,
        }
    }

    /// The same origin, its calls' requests recorded on `call`.
    fn recording_on<'b>(self, call: &'b std::sync::Arc<crate::run_requests::CallRequests>) -> CallOrigin<'b>
    where
        'a: 'b,
    {
        match self {
            CallOrigin::Run(in_run) => CallOrigin::Run(InRun { call: Some(call), ..in_run }),
            CallOrigin::Arrival => CallOrigin::Arrival,
            CallOrigin::Command(state) => CallOrigin::Command(state),
        }
    }
}

/// The `settings` a call carries: the install's fields under the setting names
/// the module declares, the construction's position args lying over them.
/// Never the state id, which an entry written by hand could hold among its
/// settings: a module must neither see nor choose it.
fn settings_sent(declared: &[String], install: Option<&Fields>, position: Option<&serde_json::Value>) -> Option<serde_json::Value> {
    let base = install.map(|fields| serde_json::Value::Object(declared.iter().filter_map(|s| fields.get(s).map(|v| (s.clone(), json!(v)))).collect()));
    let mut settings = match (base, position) {
        (Some(serde_json::Value::Object(mut base)), Some(serde_json::Value::Object(position))) => {
            base.extend(position.clone());
            Some(serde_json::Value::Object(base))
        }
        (base, None) => base,
        (_, position) => position.cloned(),
    };
    if let Some(serde_json::Value::Object(sent)) = &mut settings {
        sent.retain(|name, _| !name.eq_ignore_ascii_case(crate::secrets::STATE_ID_FIELD));
    }
    settings
}

/// `named` (settings, or a credential's fields) with every member a `jwtBearer`
/// declaration of the module names as its key taken out, whatever else also
/// names it: listen-fire signs with that field.
fn without_keys(withheld: &Withheld<'_>, mut named: serde_json::Value) -> serde_json::Value {
    if let serde_json::Value::Object(members) = &mut named {
        members.retain(|name, _| !withheld.holds(name));
    }
    named
}

/// One call as `credential`, its bearer secret read off `signer` (the entry
/// whose secret the external checks; today the credential itself).
pub async fn send(
    target: &Target<'_>,
    credentials: &Credentials,
    credential: Option<&Credential>,
    signer: Option<&Credential>,
    sending: Sending<'_>,
) -> Result<Js, SendError> {
    let name = credential.or(signer).map(|c| c.name.clone());
    let module = &target.external.manifest.name;
    let run = sending.origin.run_requests().cloned();
    let package = target.external.manifest.module_name().unwrap_or(module);
    if let Some(run) = &run {
        run.room_for(package).map_err(|message| SendError::RequestLimit { message, sent: false })?;
    }
    let own = std::sync::Arc::new(crate::run_requests::CallRequests::default());
    let sending = Sending { origin: sending.origin.recording_on(&own), ..sending };
    // Boxed: inline, the call's state is copied into every frame and future on
    // the way down from a segment, and a debug build's test thread overflowed.
    let sent = Box::pin(sent_as(target, credentials, credential, signer, sending)).await;
    if let Some(run) = &run
        && let Some(failed) = failed_by_the_limit(&own, run, package)
    {
        return Err(failed);
    }
    sent.map_err(|error| match (error, name) {
        // The module names its vendor, not the connection: a run's error must say which credential to fix.
        (SendError::Rpc(RpcError::Protocol { code, message, method, refusal }), Some(name)) if code == "unauthorized" || code == CREDENTIAL_REFUSED_CODE => {
            SendError::Rpc(RpcError::Protocol { code, message: format!("credential \"{name}\" was refused — module \"{module}\" says: {message}"), method, refusal })
        }
        (error, _) => error,
    })
}

/// A request of this call that the run's limit refused fails the call by the limit, whatever the module made of
/// the refusal; a refusal of another call of the run does not.
fn failed_by_the_limit(own: &crate::run_requests::CallRequests, run: &crate::run_requests::RunRequests, package: &str) -> Option<SendError> {
    own.refused().then(|| SendError::RequestLimit { message: run.reached(package), sent: own.sent() })
}

async fn sent_as(
    target: &Target<'_>,
    credentials: &Credentials,
    credential: Option<&Credential>,
    signer: Option<&Credential>,
    sending: Sending<'_>,
) -> Result<Js, SendError> {
    let Some(credential) = credential else {
        let bearer = bearer_of(target, signer.map(|s| (s.name.as_str(), current_fields(s)))).map_err(SendError::Before)?;
        return post(target, credentials, &sending, bearer.as_deref(), Presented::default()).await.map_err(SendError::Before)?.answer.map_err(SendError::Rpc);
    };
    let family = secrets_of(credential);
    let bearer_for = |record: &Record| -> Result<Option<String>, SendError> {
        let signed_by = match signer {
            Some(s) if s.name == credential.name => Some((s.name.as_str(), record.fields.clone())),
            Some(s) => Some((s.name.as_str(), current_fields(s))),
            None => None,
        };
        bearer_of(target, signed_by).map_err(SendError::Before)
    };
    // `credential_refused`: the module says the provider refused the token.
    let module = &target.external.manifest.name;
    let unauthorized = |error: &SendError| match error {
        SendError::Rpc(RpcError::Protocol { code, message, .. }) if code == "unauthorized" || code == CREDENTIAL_REFUSED_CODE => {
            Some(format!("module \"{module}\" says: {message}"))
        }
        _ => None,
    };

    // The protocol carries one credential per request, under the declared
    // alternative it fills (its binding; a hand written one fills the first).
    let declared = match &credential.binding {
        Binding::Credential(name) => match target.declarations.iter().find(|d| d.name == *name) {
            Some(declaration) => Some(declaration),
            None if target.declarations.is_empty() => None,
            None => {
                return Err(SendError::Before(format!(
                    "credential \"{}\" is bound to \"{name}\", which module \"{}\" does not declare",
                    credential.name, target.external.manifest.name
                )));
            }
        },
        _ => target.declarations.first(),
    };
    let Some(declaration) = declared else {
        let Some(refresher) = fields_refresher(credential, sending.origin.run_requests()) else {
            let record = Record::of(current_fields(credential));
            let bearer = bearer_for(&record)?;
            return post(target, credentials, &sending, bearer.as_deref(), Presented::entry(credential, &record.fields)).await.map_err(SendError::Before)?.answer.map_err(SendError::Rpc);
        };
        let refresher = Some(refresher);
        return with_secret(&family, &credential.name, refresher.as_deref(), unauthorized, |record| {
            let sending = &sending;
            async move {
                let bearer = bearer_for(&record)?;
                post(target, credentials, sending, bearer.as_deref(), Presented::entry(credential, &record.fields)).await.map_err(SendError::Before)?.answer.map_err(SendError::Rpc)
            }
        })
        .await;
    };
    let adapter_type = &target.external.manifest.name;
    // A component runs in this process: its credential never crosses a wire.
    if let Some(address) = target.reached.address()
        && !is_credential_channel(address)
    {
        return Err(SendError::Before(format!(
            "Remote adapter \"{adapter_type}\" at {address}: a credential is sent only over HTTPS or to a loopback address"
        )));
    }
    let refresher = declared_refresher(target, credentials, credential, declaration, &sending, &bearer_for);
    if let (Some(jwt), Some(refresher)) = (declaration.jwt_bearer(), refresher.as_deref()) {
        crate::secret_stores::refuse_environment_token_fields(credential, jwt).map_err(SendError::Before)?;
        let record = family.resolve(&credential.name)?;
        // The call's own check, made before any token is: an entry that holds a private key where the module would
        // be sent it fails before anything is signed or exchanged, here or in a refresh the call makes later.
        let sent = json!({ "name": declaration.name, "fields": declared_fields(declaration, &record.fields) });
        carrying(&CarryingFor { target, credentials, sending: &sending, presented: &Presented { sent: Some(sent), ..Presented::entry(credential, &record.fields) } }).map_err(SendError::Before)?;
        // A token is made before the first call: an entry holds none until then, and one with no end is never stale by time.
        if !["access_token", "expires_at"].iter().all(|field| record.fields.get(*field).is_some_and(|value| !value.is_empty())) {
            family.refresh(&credential.name, &record.version, refresher).await?;
        }
    }
    with_secret(&family, &credential.name, refresher.as_deref(), unauthorized, |record| {
        let (sending, family) = (&sending, &family);
        async move {
            let bearer = bearer_for(&record)?;
            let sent = json!({ "name": declaration.name, "fields": declared_fields(declaration, &record.fields) });
            let Answered { answer, update, .. } = post(target, credentials, sending, bearer.as_deref(), Presented { sent: Some(sent), ..Presented::entry(credential, &record.fields) }).await.map_err(SendError::Before)?;
            if let Some(update) = update {
                store_update(target, family, &credential.name, declaration, &update, &record).await?;
            }
            answer.map_err(SendError::Rpc)
        }
    })
    .await
}

/// The credential a call is made as (which the limiter counts a `credential`
/// limit by, and whose module state the call is lent), and what of it is
/// sent, for a declared one.
#[derive(Default)]
struct Presented<'a> {
    credential: Option<AsRead<'a>>,
    sent: Option<serde_json::Value>,
}

/// A credential as one call reads it.
#[derive(Clone, Copy)]
struct AsRead<'a> {
    name: &'a str,
    /// The fields the call's secret is taken from.
    #[cfg_attr(not(feature = "wasm"), allow(dead_code))]
    fields: &'a Fields,
}

impl<'a> Presented<'a> {
    fn entry(credential: &'a Credential, fields: &'a Fields) -> Presented<'a> {
        Presented { credential: Some(AsRead { name: &credential.name, fields }), sent: None }
    }
}

impl<'a> AsRead<'a> {
    /// The credential the call's module state is lent by: its state id is
    /// read from the fields the secret is taken from, never from the entry as
    /// loaded, so the state and the secret are always the same sign-in's.
    #[cfg(feature = "wasm")]
    fn lent_by(self) -> crate::state_lending::CarriedCredential<'a> {
        crate::state_lending::CarriedCredential { name: self.name, state_id: crate::secrets::state_id_of(self.fields) }
    }
}

/// How a call is counted against its module's limits, until it answers.
enum Counted {
    /// The call itself holds a permit.
    Call(#[allow(dead_code)] Held),
    /// The module asks the limits door before each request to its provider.
    Door(#[allow(dead_code)] Ticket),
    /// listen-fire asks the limiter before each request it sends for a component (crate::request_gate).
    #[cfg(feature = "wasm")]
    Requests(#[allow(dead_code)] crate::request_gate::CallTicket),
}

/// How one call is counted, and what it carries for that: the door's address for a served module, the
/// gate its requests ask for a component.
struct Counting {
    counted: Counted,
    host_limits: Option<serde_json::Value>,
    #[cfg(feature = "wasm")]
    requests: module_component::RequestLimits,
}

/// What `counting` counts one call of a module by.
struct CountingFor<'a> {
    target: &'a Target<'a>,
    caller: &'a Caller<'a>,
    request: &'a crate::limiter::Acquire,
    limiter: &'a std::sync::Arc<dyn crate::limiter::Limiter>,
    method: &'a str,
    /// The run the call is made inside, whose count a component's every request is taken from.
    run: Option<&'a std::sync::Arc<crate::run_requests::RunRequests>>,
    /// The call's own record of its requests, which `send` reads after the call.
    call: Option<&'a std::sync::Arc<crate::run_requests::CallRequests>>,
}

/// A module that declares `hostLimits` has each request to its provider counted, and not the call: a
/// component by listen-fire as it sends the request, a served module at the limits door when it can reach
/// one. Any other call is counted whole. A component's `manifest` call at start is lent no web request: it
/// is made before listen-fire has read whether the module counts its requests.
async fn counting(counting_for: CountingFor<'_>) -> Result<Counting, String> {
    let CountingFor { target, caller, request, limiter, method, run, call } = counting_for;
    // A call not made through `send` has no one to read its record, but its requests are counted all the same.
    #[cfg(feature = "wasm")]
    let call = call.cloned().unwrap_or_default();
    #[cfg(feature = "wasm")]
    let component = matches!(target.reached, Reached::Component(_));
    #[cfg(feature = "wasm")]
    let package = target.external.manifest.module_name().unwrap_or(caller.module);
    #[cfg(feature = "wasm")]
    if component && target.limits.per_request {
        let opening = crate::request_gate::Opening { module: caller.module, credential: caller.credential.or(caller.install), request: request.clone(), limiter: limiter.clone() };
        let (gate, ticket) = crate::request_gate::HostGate::open(opening)?;
        let requests = crate::request_gate::counted_for_the_run(crate::request_gate::ForTheRun { rate: Some(gate), run, call: &call, module: package });
        return Ok(Counting { counted: Counted::Requests(ticket), host_limits: None, requests });
    }
    #[cfg(not(feature = "wasm"))]
    let _ = (caller, method, run, call);
    let door = match (target.limits.per_request, target.reached.address()) {
        (true, Some(address)) => {
            let counting = crate::limits_door::Counting { module: caller.module, credential: caller.credential.or(caller.install), request: request.clone(), limiter: limiter.clone() };
            crate::limits_door::offer(counting, address)?
        }
        _ => None,
    };
    #[cfg(feature = "wasm")]
    let requests = match (component, method == "manifest", run) {
        (true, true, _) => module_component::RequestLimits::Counted(std::sync::Arc::new(crate::request_gate::NoRequests)),
        // Not held to a rate, but each request it sends is still the run's.
        (true, false, Some(run)) => crate::request_gate::counted_for_the_run(crate::request_gate::ForTheRun { rate: None, run: Some(run), call: &call, module: package }),
        (true, false, None) | (false, _, _) => module_component::RequestLimits::NotCounted,
    };
    let (counted, host_limits) = match door {
        Some((ticket, carried)) => (Counted::Door(ticket), Some(carried)),
        None => (Counted::Call(crate::limiter::acquire(limiter, request).await?), None),
    };
    Ok(Counting {
        counted,
        host_limits,
        #[cfg(feature = "wasm")]
        requests,
    })
}

/// A call of a module, as the limiter counts it.
pub struct CallerOf<'a> {
    pub module: &'a str,
    pub credentials: &'a Credentials,
    /// The credential entry the call is made as.
    pub credential: Option<&'a str>,
    pub team: &'a str,
}

/// What a call of a module is counted as: its install's entry and the credential entry it is made as. The
/// host's own reads for the module are counted as the same.
pub fn caller_of(of: CallerOf<'_>) -> Caller<'_> {
    let CallerOf { module, credentials, credential, team } = of;
    Caller { module, install: install_of(credentials, module).map(|install| install.name.as_str()), credential, team }
}

/// One request, once the limiter slot grants it (crate::limiter): the
/// module's declared limits, and any throttle its provider reported, hold it
/// until then. A module that asks per provider request (`hostLimits`) is
/// handed the limits door instead, and the call itself is not counted, so no
/// request counts twice. A throttle it answers is reported back for the calls
/// after it. Refused before anything is counted or sent when a setting or a
/// credential field it would carry holds a private key.
async fn post(target: &Target<'_>, credentials: &Credentials, sending: &Sending<'_>, bearer: Option<&str>, presented: Presented<'_>) -> Result<Answered, String> {
    let name = &target.external.manifest.name;
    let install = install_of(credentials, name);
    let Carrying { settings, credential } = carrying(&CarryingFor { target, credentials, sending, presented: &presented })?;
    let caller = caller_of(CallerOf { module: name, credentials, credential: presented.credential.map(|c| c.name), team: sending.tenant });
    let request = caller.request(&target.limits.declared);
    let limiter = crate::limiter::slot();
    let refused = |message: String| Answered { answer: Err(RpcError::Unreachable(format!("the limiter refused a call to \"{name}\": {message}"))), update: None, retry_after_ms: None, requests: 0 };
    let (run, call) = (sending.origin.run_requests(), sending.origin.call_requests());
    let counted = match counting(CountingFor { target, caller: &caller, request: &request, limiter: &limiter, method: sending.method, run, call }).await {
        Ok(counted) => counted,
        Err(message) => return Ok(refused(message)),
    };
    #[cfg(feature = "wasm")]
    let Counting { counted, host_limits, requests } = counted;
    #[cfg(not(feature = "wasm"))]
    let Counting { counted, host_limits } = counted;
    #[cfg(feature = "wasm")]
    let (files, stored_here) = crate::files_lending::lending_recorded(crate::files_lending::FilesFor { method: sending.method, origin: sending.origin, tenant: sending.tenant, params: &sending.params });
    let carried = Carried {
        credential,
        settings: settings.filter(|s| s.as_object().is_some_and(|o| !o.is_empty())),
        host_limits,
        inbound: target.inbound_url.map(|url| json!({ "url": url })),
        #[cfg(feature = "wasm")]
        state: Some(crate::state_lending::lending(crate::state_lending::LendingFor {
            method: sending.method,
            credential: presented.credential.map(AsRead::lent_by),
            module: target.external.manifest.module_name().unwrap_or(name),
            origin: sending.origin,
        })),
        #[cfg(feature = "wasm")]
        files: Some(files),
        #[cfg(feature = "wasm")]
        requests,
        #[cfg(feature = "wasm")]
        lent: match target.reached {
            Reached::Component(component) => presented.credential.and_then(|credential| crate::externals::lent_to_a_call(component.reaches().address_field.as_deref(), credential.fields)),
            Reached::Served(_) => None,
        },
    };
    // The platform in front of a served module checks its outgoing auth; a
    // component has nothing in front of it.
    let outgoing = |address: &str| crate::outgoing_auth::OutgoingAuth::of_fields(&install.map(current_fields).unwrap_or_default(), address);
    let auth = match target.reached.address().map_or(Ok(None), outgoing) {
        Ok(auth) => auth,
        Err(message) => {
            drop(counted);
            return Ok(Answered { answer: Err(RpcError::Unreachable(format!("external \"{name}\": {message}"))), update: None, retry_after_ms: None, requests: 0 });
        }
    };
    let call = Call {
        base_url: target.reached.address().unwrap_or(name),
        bearer,
        team_id: sending.tenant,
        method: sending.method,
        cache_scope_id: sending.cache_scope_id,
        params: sending.params.clone(),
        auth,
        kit_label: sending.kit_label.as_deref(),
    };
    let answered = match target.reached {
        Reached::Served(_) => post_rpc_carrying(call, carried).await,
        #[cfg(feature = "wasm")]
        Reached::Component(component) => crate::protocol::call_component_carrying(component, Module { name, package: target.external.manifest.module_name().unwrap_or(name) }, call, carried).await,
    };
    drop(counted);
    if let Some(run) = run {
        run.add(answered.requests);
    }
    // A served module's address is all the protocol layer knew to call it by.
    let mut answered = answered;
    if let Err(RpcError::AnswerTooLarge { module, .. }) = &mut answered.answer {
        *module = target.external.manifest.module_name().unwrap_or(name).to_string();
    }
    #[cfg(feature = "wasm")]
    let answered = refuse_unstored(answered, sending.method, name, &|file| stored_here.holds(file));
    #[cfg(not(feature = "wasm"))]
    let answered = refuse_unstored(answered, sending.method, name, &|_| false);
    if let Some(after) = answered.retry_after_ms
        && let Err(message) = limiter.throttle_awaited(&request.key, crate::limiter::wait_ends(crate::limiter::now_ms(), after)).await
    {
        eprintln!("listen-fire: the limiter did not take \"{name}\"'s throttle: {message}");
    }
    Ok(answered)
}

/// One call about to be made, for `carrying`.
struct CarryingFor<'a> {
    target: &'a Target<'a>,
    credentials: &'a Credentials,
    sending: &'a Sending<'a>,
    presented: &'a Presented<'a>,
}

/// The settings and the credential a call carries, every key a `jwtBearer` credential signs with left out.
struct Carrying {
    settings: Option<serde_json::Value>,
    credential: Option<serde_json::Value>,
}

/// What a call would carry, refused by name when a setting or a credential field holds a private key.
fn carrying(of: &CarryingFor<'_>) -> Result<Carrying, String> {
    let CarryingFor { target, credentials, sending, presented } = *of;
    let name = &target.external.manifest.name;
    let install_fields = install_of(credentials, name).map(current_fields);
    let stored = crate::oauth2::stored_key_fields(install_fields.iter().chain(presented.credential.map(|c| c.fields)));
    let withheld = Withheld::of(target.declarations).and_stored(&stored);
    let settings = settings_sent(target.settings, install_fields.as_ref(), sending.settings.as_ref()).map(|settings| without_keys(&withheld, settings));
    let credential = presented.sent.clone().map(|mut sent| {
        if let Some(fields) = sent.get_mut("fields") {
            *fields = without_keys(&withheld, fields.take());
        }
        sent
    });
    refuse_private_keys(PrivateKeysIn { module: name, withheld: &withheld, settings: settings.as_ref(), credential: credential.as_ref() })?;
    Ok(Carrying { settings, credential })
}

/// What one call would carry, before it is sent.
struct PrivateKeysIn<'a> {
    module: &'a str,
    withheld: &'a Withheld<'a>,
    settings: Option<&'a serde_json::Value>,
    credential: Option<&'a serde_json::Value>,
}

/// A value shaped like a private key in any setting or credential field a call would carry fails the call
/// by name, never saying the value: the key of a `jwtBearer` credential is already left out, so this
/// holds for an entry no `connect` checked (from the environment or the platform), a key stored under
/// another field's name, and a declaration that was changed to another kind.
fn refuse_private_keys(sent: PrivateKeysIn<'_>) -> Result<(), String> {
    let PrivateKeysIn { module, withheld, settings, credential } = sent;
    let holding = |value: Option<&serde_json::Value>| -> Option<String> {
        let serde_json::Value::Object(members) = value? else { return None };
        members.iter().find(|(_, value)| holds_private_key_anywhere(value)).map(|(name, _)| name.clone())
    };
    if let Some(setting) = holding(settings) {
        return Err(format!("{PRIVATE_KEY_IN_FIELD}: the setting {setting} holds a private key; {module} is sent every setting it declares"));
    }
    if let Some(field) = holding(credential.and_then(|sent| sent.get("fields"))) {
        let but = match withheld.keys() {
            keys if keys.is_empty() => String::new(),
            keys => format!(" but {}", keys.join(" and ")),
        };
        return Err(format!("{PRIVATE_KEY_IN_FIELD}: the field {field} holds a private key; {module} is sent every field{but}"));
    }
    Ok(())
}

/// The error a call fails with when it would carry a private key outside a `jwtBearer` credential's key.
pub const PRIVATE_KEY_IN_FIELD: &str = "PRIVATE_KEY_IN_FIELD";

fn holds_private_key_anywhere(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(text) => crate::oauth2::holds_private_key(text),
        serde_json::Value::Array(items) => items.iter().any(holds_private_key_anywhere),
        serde_json::Value::Object(members) => members.values().any(holds_private_key_anywhere),
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => false,
    }
}

/// A `resolveFileRef` answer `{ stored }` names a file in the host's store, so it stands only for a
/// file the same call stored: the value is compared whole against what the call's own puts made.
/// A module served as its own process is lent no store, so it stores nothing and any such answer is refused.
fn refuse_unstored(mut answered: Answered, method: &str, module: &str, held: &dyn Fn(&serde_json::Value) -> bool) -> Answered {
    if method != "resolveFileRef" {
        return answered;
    }
    let Ok(result) = &answered.answer else { return answered };
    let Some(file) = result.get("stored") else { return answered };
    if held(&crate::wire::json_of_js(file)) {
        return answered;
    }
    answered.answer = Err(RpcError::Protocol {
        code: module_wire::envelope::ADAPTER_ERROR_CODE.to_owned(),
        message: format!("\"{module}\" answered resolveFileRef with a file this call did not store"),
        method: method.to_owned(),
        refusal: None,
    });
    answered
}

/// The `Authorization` secret: the named field of the signing entry (externals.ts `callSecret`).
/// Never a field a `jwtBearer` declaration of the module names as its key, or the
/// signing entry stored as its key field, nor,
/// before any declaration is read (the start's manifest call), a value that holds
/// a private key.
fn bearer_of(target: &Target<'_>, signer: Option<(&str, Fields)>) -> Result<Option<String>, String> {
    let external = target.external;
    let Some(auth) = &external.manifest.auth else { return Ok(None) };
    let name = &external.manifest.name;
    let Some((signer, fields)) = signer else {
        return Err(format!("external \"{name}\" needs a credential (its auth field is \"{}\")", auth.field));
    };
    let field = &auth.field;
    let stored = crate::oauth2::stored_key_fields(std::iter::once(&fields));
    if Withheld::of(target.declarations).and_stored(&stored).holds(field) {
        return Err(format!("external \"{name}\" sends its credential's {field} as the bearer, which is the key of a jwtBearer credential; listen-fire does not send it to the module"));
    }
    match fields.get(field) {
        Some(secret) if crate::oauth2::holds_private_key(secret) => {
            Err(format!("external \"{name}\" sends its credential's {field} as the bearer, and it holds a private key; listen-fire does not send a private key as a bearer"))
        }
        Some(secret) => Ok(Some(secret.clone())),
        None => Err(format!("credential \"{signer}\" has no \"{field}\" field, which external \"{name}\" sends")),
    }
}

/// HTTPS, or plain HTTP to a loopback address (`isCredentialChannel`).
fn is_credential_channel(base_url: &str) -> bool {
    use crate::module_transport::Address;
    Address::parse(base_url).is_ok_and(|address| matches!(address, Address::Tcp { tls: true, .. }) || address.is_local())
}

/// Where a credential no manifest declares is refreshed (`fields_refresher`).
pub const TOKEN_URL_FIELD: &str = "token_url";

/// listen-fire's own convention for a credential no manifest declares: `refresh_token`
/// and `token_url` among its fields, the client in the form body.
fn fields_refresher<'a>(credential: &Credential, run: Option<&std::sync::Arc<crate::run_requests::RunRequests>>) -> Option<Box<Refresher<'a>>> {
    let fields = current_fields(credential);
    let token_url = fields.get(TOKEN_URL_FIELD)?.clone();
    fields.get("refresh_token")?;
    let run = run.cloned();
    Some(Box::new(move |current: Record| -> LocalFuture<'a, Result<Fields, RefreshFailure>> {
        let (token_url, run) = (token_url.clone(), run.clone());
        Box::pin(async move {
            count_refresh(run.as_deref());
            refresh_grant(&current, &token_url, Some(ClientAuth::Body), None).await.map_err(RefreshFailure::from)
        })
    }))
}

/// The host's refresher for a declared credential: the token listen-fire makes
/// for a `jwtBearer` one (crate::jwt_bearer), whatever methods the module lists;
/// else the module's own `refreshCredential` when it lists one, else the
/// generic grant for an `oauth2` one (the app: the credential's own client
/// fields, else its install's), none for a `static` one.
fn declared_refresher<'a>(
    target: &'a Target<'a>,
    credentials: &'a Credentials,
    credential: &'a Credential,
    declaration: &'a Declaration,
    sending: &'a Sending<'a>,
    bearer_for: &'a (dyn Fn(&Record) -> Result<Option<String>, SendError> + 'a),
) -> Option<Box<Refresher<'a>>> {
    if let (Some(jwt), Some(pin)) = (declaration.jwt_bearer(), crate::token_pin::pin_for(declaration, target.external)) {
        return Some(jwt_bearer_refresher(JwtBearerRefreshing { module: &target.external.manifest.name, credential: &credential.name, jwt, pin }, sending.origin.run_requests()));
    }
    if target.methods.iter().any(|m| m == "refreshCredential") {
        return Some(Box::new(move |current: Record| -> LocalFuture<'a, Result<Fields, RefreshFailure>> {
            Box::pin(async move {
                let bearer = bearer_for(&current).map_err(String::from)?;
                let sent = json!({ "name": declaration.name, "fields": declared_fields(declaration, &current.fields) });
                let refreshing = Sending { tenant: sending.tenant, method: "refreshCredential", cache_scope_id: sending.cache_scope_id, params: json!({}), settings: None, kit_label: crate::protocol::kit_call_label("refreshCredential"), origin: sending.origin };
                let presented = Presented { sent: Some(sent), ..Presented::entry(credential, &current.fields) };
                let Answered { answer, update, .. } = post(target, credentials, &refreshing, bearer.as_deref(), presented).await?;
                let result = answer.map_err(|e| e.message())?;
                let mut changed = match update {
                    Some(update) => update_of(&target.external.manifest.name, &update)?.1,
                    None => Fields::new(),
                };
                let fields = result.get("fields").and_then(string_fields).ok_or_else(|| {
                    crate::protocol::shape_error("refreshCredential", &target.external.manifest.name, &result, "fields: expected a record of strings")
                })?;
                changed.extend(fields);
                stored_fields(target, declaration, changed).map_err(RefreshFailure::from)
            })
        }));
    }
    let oauth2 = declaration.oauth2()?.clone();
    let run = sending.origin.run_requests().cloned();
    let own = client_from_fields(&current_fields(credential));
    let client: Option<ClientApp> = own.or_else(|| install_of(credentials, &credential.external).and_then(|i| client_from_fields(&current_fields(i))));
    Some(Box::new(move |current: Record| -> LocalFuture<'a, Result<Fields, RefreshFailure>> {
        let (oauth2, client, run) = (oauth2.clone(), client.clone(), run.clone());
        Box::pin(async move {
            count_refresh(run.as_deref());
            refresh_grant(&current, &oauth2.token_url, oauth2.client_auth, client.as_ref()).await.map_err(RefreshFailure::from)
        })
    }))
}

/// Whose `jwtBearer` credential a refresher makes the token of: an adapter's, or a role module's install entry's.
pub(crate) struct JwtBearerRefreshing<'d> {
    pub module: &'d str,
    pub credential: &'d str,
    pub jwt: &'d crate::oauth2::JwtBearerDeclaration,
    /// The pin of the whole declaration, after the install's token address override, compared before an exchange.
    pub pin: crate::token_pin::Pin,
}

/// A `jwtBearer` credential's token, made by the host: each exchange it attempts is one of the run's requests.
#[cfg(feature = "oauth")]
pub(crate) fn jwt_bearer_refresher<'a>(refreshing: JwtBearerRefreshing<'_>, run: Option<&std::sync::Arc<crate::run_requests::RunRequests>>) -> Box<Refresher<'a>> {
    let JwtBearerRefreshing { module, credential, jwt, pin } = refreshing;
    let (module, name, jwt, run) = (module.to_string(), credential.to_string(), jwt.clone(), run.cloned());
    Box::new(move |current: Record| -> LocalFuture<'a, Result<Fields, RefreshFailure>> {
        let (module, name, jwt, pin, run) = (module.clone(), name.clone(), jwt.clone(), pin.clone(), run.clone());
        Box::pin(async move {
            let on_attempt = || count_refresh(run.as_deref());
            let minting = crate::jwt_bearer::Minting {
                module: &module,
                credential: &name,
                declaration: &jwt,
                pin: &pin,
                settings: crate::token_settings::settings(),
                now_ms: crate::secrets_family::now_ms(),
                on_attempt: &on_attempt,
            };
            crate::jwt_bearer::refreshed(minting, &current).await
        })
    })
}

/// Without the `oauth` feature this listen-fire makes no token: a `jwtBearer` credential fails by name.
#[cfg(not(feature = "oauth"))]
pub(crate) fn jwt_bearer_refresher<'a>(_: JwtBearerRefreshing<'_>, _: Option<&std::sync::Arc<crate::run_requests::RunRequests>>) -> Box<Refresher<'a>> {
    Box::new(|_: Record| -> LocalFuture<'a, Result<Fields, RefreshFailure>> { Box::pin(async { Err(crate::core::NO_OAUTH.into()) }) })
}

/// The request the host sends to a token endpoint is one of the run's requests. It is counted, not held to the
/// module's rate limits: a refresh goes to the sign in server and must not wait behind the requests that wait on it.
fn count_refresh(run: Option<&crate::run_requests::RunRequests>) {
    if let Some(run) = run {
        run.add(1);
    }
}

fn string_fields(value: &Js) -> Option<Fields> {
    match value {
        Js::Obj(map) => map.iter().map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect(),
        _ => None,
    }
}

/// A `credentialUpdate` held to `WireCredentialUpdate`.
fn update_of(adapter_type: &str, update: &Js) -> Result<(String, Fields), String> {
    let name = update.get("name").and_then(Js::as_str).filter(|n| !n.is_empty());
    let fields = update.get("fields").and_then(string_fields);
    match (name, fields) {
        (Some(name), Some(fields)) => Ok((name.to_string(), fields)),
        _ => Err(crate::protocol::shape_error("credentialUpdate", adapter_type, update, "expected { name, fields }")),
    }
}

/// The fields of a module's update the host stores: the declaration's own
/// (`accepted_fields`, which refuses a `jwtBearer` credential's signing and
/// token fields), and never one the host reads as its user's configuration
/// (`externals::CONFIGURATION_FIELDS`, and the module's own address field), from a
/// module however it is reached: a base URL or an address would widen what a
/// component may reach, a token address would move where the next statement
/// goes, and the others would redirect what the host does for it.
fn stored_fields(target: &Target<'_>, declaration: &Declaration, fields: Fields) -> Result<Fields, String> {
    let adapter_type = &target.external.manifest.name;
    let (module, address_field) = match target.reached {
        Reached::Served(_) => ("a module", target.served_address_field),
        #[cfg(feature = "wasm")]
        Reached::Component(component) => ("a WebAssembly module", component.reaches().address_field.as_deref()),
    };
    configuration_refusal(Refusing { adapter_type, module, address_field }, &fields)?;
    accepted_fields(adapter_type, declaration, fields)
}

/// Whose update is judged: the module, how it is reached, and the field its user's address is in.
struct Refusing<'r> {
    adapter_type: &'r str,
    module: &'r str,
    address_field: Option<&'r str>,
}

/// A module's update refused, by name, when it carries a field the host
/// reads as its user's configuration, or its own address field, in any case.
fn configuration_refusal(refusing: Refusing<'_>, fields: &Fields) -> Result<(), String> {
    let Refusing { adapter_type, module, address_field } = refusing;
    let lends = |field: &str| address_field.is_some_and(|address| crate::secrets::same_name(address, field));
    let carried: Vec<&str> = fields.keys().map(String::as_str).filter(|field| crate::externals::is_configuration(field) || lends(field)).collect();
    match carried.is_empty() {
        true => Ok(()),
        false => Err(format!(
            "module \"{adapter_type}\" answered an update to its credential's {}: {module} may not change what its host reads as its user's configuration, which only its user sets",
            carried.join(", ")
        )),
    }
}

/// Store a `credentialUpdate` over the credential the call was sent. If the
/// stored one moved on meanwhile, the update still lands over it: losing a
/// rotated refresh token is worse than replacing a newer access token.
async fn store_update(target: &Target<'_>, family: &SecretsFamily, reference: &str, declaration: &Declaration, update: &Js, sent: &Record) -> Result<(), SendError> {
    let adapter_type = &target.external.manifest.name;
    let (name, fields) = update_of(adapter_type, update).map_err(SendError::Before)?;
    if name != declaration.name {
        return Err(SendError::Before(format!(
            "Remote adapter \"{adapter_type}\" answered an update for credential \"{name}\", which it was not sent"
        )));
    }
    let fields = stored_fields(target, declaration, fields).map_err(SendError::Before)?;
    match family.write_back(reference, &fields, &sent.version).await {
        Ok(_) => Ok(()),
        Err(SecretError::Conflict(_)) => family.update_same_sign_in(reference, &fields, sent).await.map(drop).map_err(SendError::Secret),
        Err(other) => Err(SendError::Secret(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::{Answered, RpcError, SendError, is_credential_channel, settings_sent};
    use crate::remote::CallFailure;
    use crate::secrets_family::SecretError;

    fn answered(result: crate::json::Js) -> Answered {
        Answered { answer: Ok(result), update: None, retry_after_ms: None, requests: 0 }
    }

    #[test]
    fn a_stored_answer_stands_only_for_a_file_the_call_stored_and_only_for_resolve_file_ref() {
        let held = |file: &serde_json::Value| file["id"] == "mine";
        let js = |text: &str| crate::json::Js::parse(text.as_bytes()).unwrap();
        let mine = answered(js(r#"{"stored":{"id":"mine"}}"#));
        assert_eq!(super::refuse_unstored(mine, "resolveFileRef", "m", &held).answer.unwrap().to_json(), r#"{"stored":{"id":"mine"}}"#);
        let theirs = super::refuse_unstored(answered(js(r#"{"stored":{"id":"theirs"}}"#)), "resolveFileRef", "m", &held);
        let Err(RpcError::Protocol { message, .. }) = theirs.answer else { panic!("accepted") };
        assert_eq!(message, "\"m\" answered resolveFileRef with a file this call did not store");
        let by_url = super::refuse_unstored(answered(js(r#"{"url":"http://x/y"}"#)), "resolveFileRef", "m", &held);
        assert!(by_url.answer.is_ok(), "an answer by URL is untouched");
        let other_method = super::refuse_unstored(answered(js(r#"{"stored":{"id":"theirs"}}"#)), "readRecord", "m", &held);
        assert!(other_method.answer.is_ok(), "only resolveFileRef answers a stored file");
    }

    #[test]
    fn the_state_id_is_never_sent_among_the_settings() {
        use crate::secrets_family::Fields;
        let declared = ["region".to_string(), "lf_state_id".to_string()];
        let install = Fields::from([("region".to_string(), "eu".to_string()), ("lf_state_id".to_string(), "3f1c2b8e-0000-4000-8000-000000000001".to_string())]);
        let position = serde_json::json!({ "LF_STATE_ID": "chosen", "folder": "a" });
        assert_eq!(settings_sent(&declared, Some(&install), None), Some(serde_json::json!({ "region": "eu" })));
        assert_eq!(settings_sent(&declared, Some(&install), Some(&position)), Some(serde_json::json!({ "region": "eu", "folder": "a" })));
        assert_eq!(settings_sent(&declared, None, Some(&position)), Some(serde_json::json!({ "folder": "a" })));
    }

    #[test]
    fn a_refused_credential_that_could_not_be_refreshed_answers_credential_refused() {
        let refused = SecretError::RefusedUnrefreshed { reference: "acme".into(), refusal: "token expired".into(), detail: "no refresh token".into() };
        let message = refused.message();
        let name = refused.name().to_string();
        assert_eq!(
            CallFailure::from(SendError::Secret(refused)),
            CallFailure::Adapter { message, name: Some(name.clone()), status: None, code: Some("credential_refused".to_string()), refusal: None, unanswered: false }
        );
        assert_eq!(name, "SecretRefreshFailed");
        let failed = SecretError::RefreshFailed { reference: "acme".into(), detail: "no refresh token".into() };
        assert!(matches!(CallFailure::from(SendError::Secret(failed)), CallFailure::Adapter { code: None, .. }));
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_components_update_to_any_field_its_host_reads_as_configuration_is_refused() {
        use crate::secrets_family::Fields;
        for field in crate::externals::CONFIGURATION_FIELDS {
            let update = Fields::from([("access_token".to_string(), "a".to_string()), (field.to_string(), "http://127.0.0.1:1/moved".to_string())]);
            assert_eq!(
                super::configuration_refusal(super::Refusing { adapter_type: "acme", module: "a WebAssembly module", address_field: None }, &update).unwrap_err(),
                format!("module \"acme\" answered an update to its credential's {field}: a WebAssembly module may not change what its host reads as its user's configuration, which only its user sets")
            );
        }
        let refreshed = Fields::from([("access_token".to_string(), "a".to_string()), ("refresh_token".to_string(), "r".to_string())]);
        assert_eq!(super::configuration_refusal(super::Refusing { adapter_type: "acme", module: "a WebAssembly module", address_field: None }, &refreshed), Ok(()));
    }

    /// The environment matches field names ignoring case, so a field named
    /// `CLIENT_ID` is read as `client_id`; and an install's `outgoing_*`
    /// fields decide what the host sends on the module's behalf.
    #[test]
    fn an_update_to_a_configuration_field_is_refused_whatever_its_case_and_to_an_outgoing_field() {
        use crate::secrets_family::Fields;
        for field in ["CLIENT_ID", "Oauth_Token_Url", "LF_STATE_ID", "outgoing_auth", "outgoing_audience", "outgoing_header", "outgoing_token", "OUTGOING_TOKEN"] {
            let update = Fields::from([("access_token".to_string(), "a".to_string()), (field.to_string(), "moved".to_string())]);
            assert_eq!(
                super::configuration_refusal(super::Refusing { adapter_type: "acme", module: "a module", address_field: None }, &update).unwrap_err(),
                format!("module \"acme\" answered an update to its credential's {field}: a module may not change what its host reads as its user's configuration, which only its user sets")
            );
        }
    }

    #[test]
    fn an_update_to_the_modules_own_address_field_is_refused_in_any_case_and_no_other_field_by_that_name() {
        use crate::secrets_family::Fields;
        let refusing = |address_field: Option<&'static str>| super::Refusing { adapter_type: "mcp", module: "a WebAssembly module", address_field };
        for field in ["url", "URL", "Url"] {
            let update = Fields::from([("access_token".to_string(), "a".to_string()), (field.to_string(), "http://127.0.0.1:1/moved".to_string())]);
            assert_eq!(
                super::configuration_refusal(refusing(Some("url")), &update).unwrap_err(),
                format!("module \"mcp\" answered an update to its credential's {field}: a WebAssembly module may not change what its host reads as its user's configuration, which only its user sets")
            );
            assert_eq!(super::configuration_refusal(refusing(None), &update), Ok(()), "a field its package does not name is its own to update");
        }
        let update = Fields::from([("baseUrl".to_string(), "http://127.0.0.1:1/moved".to_string())]);
        assert_eq!(super::configuration_refusal(refusing(Some("url")), &update), Ok(()), "a field named baseUrl is no longer the host's by its name");
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_components_update_naming_the_state_id_is_refused_like_any_configuration() {
        use crate::secrets_family::Fields;
        let update = Fields::from([(crate::secrets::STATE_ID_FIELD.to_string(), "other".to_string())]);
        assert_eq!(
            super::configuration_refusal(super::Refusing { adapter_type: "acme", module: "a WebAssembly module", address_field: None }, &update).unwrap_err(),
            "module \"acme\" answered an update to its credential's lf_state_id: a WebAssembly module may not change what its host reads as its user's configuration, which only its user sets"
        );
    }

    /// A process that loaded `k1` before another shell signed it in again:
    /// the call refused under the old token is retried under the new entry,
    /// and is lent the new entry's state, not the one the process loaded.
    #[cfg(feature = "wasm")]
    #[tokio::test]
    async fn a_call_is_lent_the_state_of_the_sign_in_whose_secret_it_sends() {
        use std::cell::RefCell;

        use super::{AsRead, Presented};
        use crate::protocol::RpcError;
        use crate::secrets::{Binding, Credential, Origin};
        use crate::secrets_family::{Fields, LocalFuture, RefreshFailure, Refresher, with_secret};

        let (old_id, new_id) = ("9b1f0c2e-0000-4000-8000-00000000000a", "9b1f0c2e-0000-4000-8000-00000000000b");
        let dir = std::env::temp_dir().join(format!("lf-lent-by-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secrets.yaml");
        crate::secret_stores::write_staged(&path, "k1", &format!("k1:\n  external: keeper\n  access_token: old\n  lf_state_id: {old_id}\n")).unwrap();
        crate::secrets_slot::install(std::sync::Arc::new(crate::secrets_slot::FileSecretsModule::at(&path).unwrap()));
        let fields = Fields::from([("access_token".to_string(), "old".to_string()), ("lf_state_id".to_string(), old_id.to_string())]);
        let loaded = Credential { name: "k1".into(), external: "keeper".into(), binding: Binding::Legacy, fields, origin: Origin { slot_ref: Some("k1".into()), env_fields: Default::default() } };
        let family = crate::secret_stores::secrets_of(&loaded);
        family.resolve("k1").unwrap();
        crate::secret_stores::write_staged(&path, "k1", &format!("k1:\n  external: keeper\n  access_token: new\n  lf_state_id: {new_id}\n")).unwrap();

        let refresher: Box<Refresher<'_>> = Box::new(|_| -> LocalFuture<'_, Result<Fields, RefreshFailure>> { Box::pin(async { Err("the stored entry moved on, so nothing is refreshed".into()) }) });
        let sent: RefCell<Vec<(String, Option<String>)>> = RefCell::new(Vec::new());
        let refused = |error: &SendError| matches!(error, SendError::Rpc(RpcError::Protocol { code, .. }) if code == "unauthorized").then(|| "refused".to_string());
        with_secret(&family, "k1", Some(&*refresher), refused, |record| {
            let (loaded, sent) = (&loaded, &sent);
            async move {
                let presented = Presented::entry(loaded, &record.fields);
                let lent_by = presented.credential.map(AsRead::lent_by).unwrap();
                sent.borrow_mut().push((record.fields["access_token"].clone(), lent_by.state_id.map(str::to_string)));
                match sent.borrow().len() {
                    1 => Err(SendError::Rpc(RpcError::Protocol { code: "unauthorized".into(), message: "expired".into(), method: "readRecord".into(), refusal: None })),
                    _ => Ok(()),
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(sent.into_inner(), [("old".to_string(), Some(old_id.to_string())), ("new".to_string(), Some(new_id.to_string()))]);
        assert_eq!(loaded.state_id(), Some(old_id));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An exchange the host makes for a `jwtBearer` credential inside a run is one of the run's requests; inside
    /// the gap after it, no exchange is made and nothing is counted.
    #[cfg(feature = "oauth")]
    #[test]
    fn a_jwt_bearer_exchange_in_a_run_counts_as_one_request_and_none_inside_the_gap() {
        use crate::jwt_bearer::fake::{Reply, key, token_address};
        use crate::run_requests::{Opening, RunRequests};
        use crate::secrets_family::{Fields, Record};
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let (port, seen) = token_address(vec![Reply::Answer { status: 500, body: String::new() }]).await;
            let google = r#"{"credentials": [{ "name": "gsa", "kind": "jwtBearer",
              "fields": [{ "name": "client_email", "secret": false }, { "name": "private_key" }],
              "jwtBearer": { "key": "private_key", "algorithm": "RS256", "claims": { "iss": { "field": "client_email" } },
                "audience": "tokenAddress", "statementSeconds": 300, "tokenAddress": [{ "text": "https://oauth2.googleapis.com/token" }],
                "statementIn": "assertionForm", "answer": { "token": "access_token", "expiresIn": "expires_in" } } }]}"#;
            let mut declarations = crate::oauth2::declarations_of(&crate::json::Js::parse(google.as_bytes()).unwrap()).unwrap();
            let crate::oauth2::DeclarationKind::JwtBearer(jwt) = &mut declarations[0].kind else { panic!("a jwtBearer declaration") };
            crate::oauth2::token_address_override("wake", jwt, &format!("http://127.0.0.1:{port}/token")).unwrap();
            let pin = crate::token_pin::pin_of(&declarations[0], "@acme/wake").unwrap();
            let run = std::sync::Arc::new(RunRequests::open(Opening { run_id: "r-1", limit: 10, before: 3, env: &|_| None }).unwrap());
            let refreshing = super::JwtBearerRefreshing { module: "wake", credential: "gsa", jwt: declarations[0].jwt_bearer().unwrap(), pin: pin.clone() };
            let refresher = super::jwt_bearer_refresher(refreshing, Some(&run));
            let mut fields = Fields::from([("client_email".to_string(), "wake@p.example".to_string()), ("private_key".to_string(), key("pkcs8_2048.pem"))]);
            fields.extend(pin.fields());
            let failed = refresher(Record::of(fields.clone())).await.unwrap_err();
            assert_eq!((run.made_here(), run.made()), (1, 4), "the exchange is one of the run's requests");
            let mut marked = fields;
            marked.extend(failed.written);
            refresher(Record::of(marked)).await.unwrap_err();
            assert_eq!(seen.borrow().len(), 1, "no exchange inside the gap");
            assert_eq!(run.made_here(), 1, "and nothing counted for it");
        });
    }

    #[tokio::test]
    async fn a_token_refresh_the_host_sends_in_a_run_counts_as_one_request() {
        use crate::run_requests::{Opening, RunRequests};
        use crate::secrets::{Binding, Credential, Origin};
        use crate::secrets_family::{Fields, Record};

        let fields = Fields::from([("token_url".to_string(), "http://127.0.0.1:1/token".to_string()), ("refresh_token".to_string(), "r".to_string())]);
        let credential = Credential { name: "k1".into(), external: "keeper".into(), binding: Binding::Legacy, fields: fields.clone(), origin: Origin { slot_ref: None, env_fields: Default::default() } };
        let run = std::sync::Arc::new(RunRequests::open(Opening { run_id: "r-1", limit: 10, before: 3, env: &|_| None }).unwrap());
        let refresher = super::fields_refresher(&credential, Some(&run)).unwrap();
        let _ = refresher(Record::of(fields.clone())).await;
        assert_eq!((run.made_here(), run.made()), (1, 4));
        let outside = super::fields_refresher(&credential, None).unwrap();
        let _ = outside(Record::of(fields)).await;
        assert_eq!(run.made_here(), 1, "a refresh outside a run charges no run");
    }

    #[test]
    fn a_credential_goes_only_over_https_or_to_loopback() {
        assert!(is_credential_channel("https://crm.example.com/rpc"));
        assert!(is_credential_channel("http://127.0.0.1:5557/"));
        assert!(is_credential_channel("http://localhost:5557/"));
        assert!(is_credential_channel("http://[::1]:5557/"));
        assert!(!is_credential_channel("http://crm.example.com/"));
        assert!(!is_credential_channel("http://10.0.0.1/"));
        assert!(is_credential_channel("unix:/tmp/lf-1.sock"));
    }
}

#[cfg(all(test, feature = "wasm"))]
mod counting_tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use module_component::{NotAdmitted, RequestLimits};

    use super::{Counted, Counting, CountingFor, Target, counting};
    use crate::externals::{External, ExternalManifest, Reached};
    use crate::json::Js;
    use crate::limiter::{Caller, Limiter, ModuleLimits, module_limits_of};
    use crate::request_gate::tests::{Scripted, hello_component, on_one_thread};
    use crate::run_requests::{CallRequests, RunRequests};

    const DECLARES: &str = r#"{"hostLimits":true,"limits":[{"scope":"credential","concurrent":4}]}"#;

    #[test]
    fn a_module_cannot_update_a_claim_or_address_field() {
        let manifest = r#"{"credentials":[{ "name": "gh_app", "kind": "jwtBearer",
            "fields": [{ "name": "app_id", "secret": false }, { "name": "installation_id", "secret": false }, { "name": "private_key" }],
            "jwtBearer": { "key": "private_key", "algorithm": "RS256", "claims": { "iss": { "field": "app_id" } }, "audience": "none", "statementSeconds": 540,
              "tokenAddress": [{ "text": "https://api.github.com/" }, { "text": "app/installations/" }, { "field": "installation_id" }, { "text": "/access_tokens" }],
              "statementIn": "bearerHeader", "answer": { "token": "token", "expiresAt": "expires_at" } } }]}"#;
        let declaration = crate::oauth2::declarations_of(&Js::parse(manifest.as_bytes()).unwrap()).unwrap().remove(0);
        let external = External { dir: "/x".into(), manifest: ExternalManifest::of_component("gh", "@acme/gh"), installed: None };
        let limits = ModuleLimits::default();
        let component = Reached::Component(hello_component());
        let process = Reached::Served(crate::module_hosts::Lease::remote("http://127.0.0.1:1/"));
        for reached in [&component, &process] {
            let target = Target { external: &external, reached, declarations: &[], methods: &[], settings: &[], limits: &limits, inbound_url: None, served_address_field: None };
            let update = crate::secrets_family::Fields::from([("installation_id".to_string(), "another".to_string())]);
            assert_eq!(
                super::stored_fields(&target, &declaration, update).unwrap_err(),
                "CREDENTIAL_UPDATE_REFUSED: module \"gh\" answered an update to its credential's installation_id: listen-fire signs with them, and only the person who connected the credential sets them"
            );
        }
    }

    /// A module served as its own process may no longer change what its host reads as its user's
    /// configuration either: its `oauth_token_url` would move where the next statement goes. A field
    /// named `baseUrl` is the module's own here: it names no address field, so the host reads nothing from it.
    #[test]
    fn a_process_modules_update_to_a_configuration_field_is_refused() {
        let declaration = crate::oauth2::declarations_of(&Js::parse(br#"{"credentials":[{ "name": "acme", "kind": "static", "fields": [{ "name": "baseUrl" }, { "name": "base_url_override" }, { "name": "oauth_token_url" }, { "name": "note" }] }]}"#).unwrap()).unwrap().remove(0);
        let external = External { dir: "/x".into(), manifest: ExternalManifest::of_component("acme", "@acme/acme"), installed: None };
        let limits = ModuleLimits::default();
        let process = Reached::Served(crate::module_hosts::Lease::remote("http://127.0.0.1:1/"));
        let target = Target { external: &external, reached: &process, declarations: &[], methods: &[], settings: &[], limits: &limits, inbound_url: None, served_address_field: None };
        let own = crate::secrets_family::Fields::from([("baseUrl".to_string(), "https://elsewhere.example/".to_string())]);
        assert!(super::stored_fields(&target, &declaration, own).is_ok());
        for field in ["base_url_override", "oauth_token_url"] {
            let update = crate::secrets_family::Fields::from([(field.to_string(), "https://elsewhere.example/".to_string())]);
            assert_eq!(
                super::stored_fields(&target, &declaration, update).unwrap_err(),
                format!("module \"acme\" answered an update to its credential's {field}: a module may not change what its host reads as its user's configuration, which only its user sets")
            );
        }
        let note = crate::secrets_family::Fields::from([("note".to_string(), "n".to_string())]);
        assert!(super::stored_fields(&target, &declaration, note).is_ok());
    }

    /// A served module's update to its own address field (its package's `lf.addressField`) is refused in any
    /// letter case, as a component's is; another field of its own is stored.
    #[test]
    fn a_served_modules_update_to_its_own_address_field_is_refused_in_any_case() {
        let declaration = crate::oauth2::declarations_of(&Js::parse(br#"{"credentials":[{ "name": "acme", "kind": "static", "fields": [{ "name": "baseUrl" }, { "name": "note" }] }]}"#).unwrap()).unwrap().remove(0);
        let external = External { dir: "/x".into(), manifest: ExternalManifest::of_component("acme", "@acme/acme"), installed: None };
        let limits = ModuleLimits::default();
        let process = Reached::Served(crate::module_hosts::Lease::remote("http://127.0.0.1:1/"));
        let target = Target { external: &external, reached: &process, declarations: &[], methods: &[], settings: &[], limits: &limits, inbound_url: None, served_address_field: Some("baseUrl") };
        for field in ["baseUrl", "BASEURL", "baseurl"] {
            let update = crate::secrets_family::Fields::from([(field.to_string(), "https://elsewhere.example/".to_string())]);
            assert_eq!(
                super::stored_fields(&target, &declaration, update).unwrap_err(),
                format!("module \"acme\" answered an update to its credential's {field}: a module may not change what its host reads as its user's configuration, which only its user sets")
            );
        }
        let note = crate::secrets_family::Fields::from([("note".to_string(), "n".to_string())]);
        assert!(super::stored_fields(&target, &declaration, note).is_ok());
    }

    /// How `post` counts one call of the hello component as the external `crm`, made as `alice_crm`.
    async fn counted(limits: &ModuleLimits, method: &str, limiter: &Arc<Scripted>) -> Counting {
        counted_in(limits, method, limiter, None).await
    }

    /// `counted`, for a call made inside `run`.
    async fn counted_in(limits: &ModuleLimits, method: &str, limiter: &Arc<Scripted>, in_run: Option<(&Arc<RunRequests>, &Arc<CallRequests>)>) -> Counting {
        let (run, call) = (in_run.map(|(run, _)| run), in_run.map(|(_, call)| call));
        let external = External { dir: "/x".into(), manifest: ExternalManifest::of_component("crm", "@acme/crm"), installed: None };
        let reached = Reached::Component(hello_component());
        let target = Target { external: &external, reached: &reached, declarations: &[], methods: &[], settings: &[], limits, inbound_url: None, served_address_field: None };
        let caller = Caller { module: "crm", install: None, credential: Some("alice_crm"), team: "local" };
        let request = caller.request(&limits.declared);
        let limiter: Arc<dyn Limiter> = limiter.clone();
        counting(CountingFor { target: &target, caller: &caller, request: &request, limiter: &limiter, method, run, call }).await.ok().expect("counted")
    }

    /// Inside a run each request a component sends is one of the run's, whether or not the module declares
    /// limits: the declared limits are asked first, and the run's count after, so a request past the run's
    /// limit is refused with the run's text and gives back the place its limits granted.
    #[test]
    fn inside_a_run_every_request_of_a_component_is_counted_whether_or_not_it_declares_host_limits() {
        on_one_thread(async {
            let declared = module_limits_of(&Js::parse(DECLARES.as_bytes()).unwrap()).unwrap();
            for limits in [declared, ModuleLimits::default()] {
                let run = Arc::new(crate::run_requests::RunRequests::open(crate::run_requests::Opening { run_id: "r-1", limit: 2, before: 1, env: &|_| None }).unwrap());
                let call = Arc::new(CallRequests::default());
                let limiter = Arc::new(Scripted::default());
                // The call's ticket is held while its requests ask, as `post` holds it until the call answers.
                let Counting { counted: _ticket, requests, .. } = counted_in(&limits, "records.list", &limiter, Some((&run, &call))).await;
                let RequestLimits::Counted(gate) = requests else { panic!("a run's component requests are not counted") };
                assert!(gate.key().ends_with("run r-1"), "{}", gate.key());
                let by = Instant::now() + Duration::from_secs(5);
                assert!(gate.admit(by).await.is_ok());
                let Err(NotAdmitted::PastCeiling(refused)) = gate.admit(by).await else { panic!("a request past the run's limit was let out") };
                assert!(refused.starts_with("Run request limit reached: this run made 2 requests to outside systems"), "{refused}");
                assert!(refused.contains("The next was to \"@acme/crm\"."), "{refused}");
                assert_eq!((run.made_here(), call.sent(), call.refused()), (1, true, true));
            }
            // A manifest call is never the run's: it is made at start.
            let run = Arc::new(crate::run_requests::RunRequests::open(crate::run_requests::Opening { run_id: "r-1", limit: 2, before: 0, env: &|_| None }).unwrap());
            let Counting { requests, .. } = counted_in(&ModuleLimits::default(), "manifest", &Arc::new(Scripted::default()), Some((&run, &Arc::default()))).await;
            let RequestLimits::Counted(none) = requests else { panic!("a manifest call's requests are not refused") };
            assert!(none.admit(Instant::now() + Duration::from_secs(5)).await.is_err());
        });
    }

    /// Two calls of one run in flight, one refused at the limit: only the refused call fails by the limit, and the
    /// other, which completed, is answered as it completed.
    #[test]
    fn a_call_fails_by_the_run_limit_only_by_its_own_refused_request() {
        on_one_thread(async {
            let run = Arc::new(RunRequests::open(crate::run_requests::Opening { run_id: "r-1", limit: 1, before: 0, env: &|_| None }).unwrap());
            let (completed, refused) = (Arc::new(CallRequests::default()), Arc::new(CallRequests::default()));
            let limiter = Arc::new(Scripted::default());
            let Counting { requests: first, .. } = counted_in(&ModuleLimits::default(), "records.list", &limiter, Some((&run, &completed))).await;
            let Counting { requests: second, .. } = counted_in(&ModuleLimits::default(), "records.list", &limiter, Some((&run, &refused))).await;
            let (RequestLimits::Counted(first), RequestLimits::Counted(second)) = (first, second) else { panic!("a run's component requests are not counted") };
            let by = Instant::now() + Duration::from_secs(5);
            assert!(first.admit(by).await.is_ok());
            assert!(second.admit(by).await.is_err());
            assert!(super::failed_by_the_limit(&completed, &run, "@acme/crm").is_none(), "the completed call failed by another call's refusal");
            let Some(super::SendError::RequestLimit { message, sent }) = super::failed_by_the_limit(&refused, &run, "@acme/crm") else { panic!("the refused call did not fail by the limit") };
            assert!(message.starts_with("Run request limit reached"), "{message}");
            assert!(!sent, "nothing of the refused call went out");
        });
    }

    /// A write that sent a request and then had a later one refused may have been applied; one refused before
    /// anything of it went out was not.
    #[test]
    fn a_write_the_limit_stopped_after_a_request_went_out_may_have_applied() {
        use crate::segment::WriteOutcome;
        let run = RunRequests::open(crate::run_requests::Opening { run_id: "r-1", limit: 1, before: 0, env: &|_| None }).unwrap();
        let call = CallRequests::default();
        call.take_one(&run, "@acme/crm").unwrap();
        assert!(call.take_one(&run, "@acme/crm").is_err());
        let failed: crate::remote::CallFailure = super::failed_by_the_limit(&call, &run, "@acme/crm").expect("failed by the limit").into();
        assert_eq!(failed.name(), Some(crate::run_requests::RUN_REQUEST_LIMIT_NAME));
        assert_eq!(WriteOutcome::of_failed("createRecord", &failed), Some(WriteOutcome::MayHaveApplied));
        let unsent = crate::remote::CallFailure::RequestLimit { message: "stop".into(), sent: false };
        assert_eq!(WriteOutcome::of_failed("createRecord", &unsent), Some(WriteOutcome::NotApplied));
        assert_eq!(WriteOutcome::of_failed("records.list", &failed), None);
    }

    #[test]
    fn a_component_that_declares_host_limits_starts_and_its_call_is_not_counted() {
        on_one_thread(async {
            // Its manifest is read, and nothing at start refuses it any more.
            let limits = module_limits_of(&Js::parse(DECLARES.as_bytes()).unwrap()).unwrap();
            assert!(limits.per_request);
            let limiter = Arc::new(Scripted::default());
            let Counting { counted, host_limits, requests } = counted(&limits, "records.list", &limiter).await;
            assert!(matches!(counted, Counted::Requests(_)), "the call was counted whole");
            assert!(host_limits.is_none(), "a component is handed no door");
            assert_eq!(limiter.acquired.load(Ordering::SeqCst), 0, "the limiter was asked for the call itself");
            let RequestLimits::Counted(gate) = requests else { panic!("its requests are not counted") };
            assert!(gate.admit(Instant::now() + Duration::from_secs(5)).await.is_ok());
            assert_eq!(limiter.acquired.load(Ordering::SeqCst), 1, "its request was counted");
        });
    }

    /// Every call listen-fire makes to an adapter component goes through `post`, so through `counting`: the
    /// start's manifest call, then the module's methods (describe, a listen's poll, a record read, a file's
    /// resolve, a credential's refresh, `check`'s own manifest call through the same start). A call made
    /// to a component that fills a role (`call_role`) is refused by a component loaded as an adapter.
    #[test]
    fn every_call_of_a_host_limits_component_is_counted() {
        on_one_thread(async {
            let limits = module_limits_of(&Js::parse(DECLARES.as_bytes()).unwrap()).unwrap();
            for method in ["manifest", "describe", "listen.poll", "records.list", "resolveFileRef", "refreshCredential"] {
                let limiter = Arc::new(Scripted::default());
                let Counting { counted, requests, .. } = counted(&limits, method, &limiter).await;
                assert!(matches!(counted, Counted::Requests(_)), "{method} was counted whole");
                let RequestLimits::Counted(gate) = requests else { panic!("{method}'s requests are not counted") };
                assert_eq!(gate.key(), "crm|throttle|alice_crm\ncrm|credential|alice_crm|0", "{method}");
            }
            // The start's manifest call, before the host has read `hostLimits`: no request of it goes out.
            let limiter = Arc::new(Scripted::default());
            let Counting { requests, .. } = counted(&ModuleLimits::default(), "manifest", &limiter).await;
            let RequestLimits::Counted(none) = requests else { panic!("the start's manifest call may send requests uncounted") };
            let Err(NotAdmitted::PastCeiling(refused)) = none.admit(Instant::now() + Duration::from_secs(5)).await else { panic!("a manifest request was let out") };
            assert_eq!(refused, "listen-fire sends no web request for a module's manifest call");
            // A component that declares no `hostLimits` is counted per call, as before.
            let limiter = Arc::new(Scripted::default());
            let Counting { counted, requests, .. } = counted(&ModuleLimits::default(), "records.list", &limiter).await;
            assert!(matches!((counted, requests), (Counted::Call(_), RequestLimits::NotCounted)));
            assert_eq!(limiter.acquired.load(Ordering::SeqCst), 1);
            assert!(hello_component().call_role(b"{}").await.is_err(), "a component loaded as an adapter took a role's call");
        });
    }
}
