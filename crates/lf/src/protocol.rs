//! Adapter protocol 2's transport: one POST per call
//! (docs/contracts/adapter-protocol.md), the envelope `{ ok, result }` or
//! `{ ok: false, error }`, both over HTTP 200. The same request the TypeScript
//! client writes (movement-engine `protocol/client.ts` `postRpc`), failing
//! with the same errors: a transport error for a non-2xx answer, a protocol
//! error carrying the server's `{code, message}`, a shape error for an
//! envelope that is neither.
//!
//! Over a Unix socket, plain HTTP or HTTPS (crate::module_transport), with
//! the install's outgoing auth (crate::outgoing_auth) for a module behind a
//! platform's own sign-in; no retry: the TypeScript client retries nothing
//! either.

use serde_json::json;

use crate::json::Js;
use crate::outgoing_auth::OutgoingAuth;

pub use module_wire::envelope::{ADAPTER_TEAM_HEADER, CREDENTIAL_REFUSED_CODE, PROTOCOL_VERSION, shape_error};

/// The highest minor of adapter protocol 2 this listen-fire speaks: it reads a module
/// stating 2.0 to 2.`SPEAKS_MINOR` (`PROTOCOL_MINOR`).
pub const SPEAKS_MINOR: u64 = 15;

/// The module a refusal names: an external, or a core module of a slot, with
/// its package and version when listen-fire found its `package.json`.
pub struct Speaker<'a> {
    pub name: &'a str,
    pub slot: Option<&'a str>,
    pub package: Option<Package>,
}

/// A module's `package.json` name and version.
pub struct Package {
    pub name: String,
    pub version: String,
}

impl Package {
    /// The package in `dir`, when it has a `package.json` naming both.
    pub fn in_dir(dir: &std::path::Path) -> Option<Package> {
        let text = std::fs::read(dir.join("package.json")).ok()?;
        let json = Js::parse(&text).ok()?;
        let field = |key: &str| json.get(key).and_then(Js::as_str).map(str::to_string);
        Some(Package { name: field("name")?, version: field("version")? })
    }
}

/// Whether this listen-fire reads a module whose manifest is `raw`, and if not, why,
/// naming both sides (`protocolStanding`, in the same words). An unstated
/// minor is 2.0 and always passes.
pub fn protocol_standing(raw: &Js, speaker: &Speaker) -> Result<(), String> {
    standing_within(raw, speaker, SPEAKS_MINOR)
}

/// `protocol_standing` for a listen-fire that speaks 2.0 to 2.`speaks_minor`.
fn standing_within(raw: &Js, speaker: &Speaker, speaks_minor: u64) -> Result<(), String> {
    const MAJOR: u64 = 2;
    let named = match speaker.slot {
        None => format!("external \"{}\"", speaker.name),
        Some(slot) => format!("core module \"{}\" ({slot} slot)", speaker.name),
    };
    let subject = match &speaker.package {
        None => named,
        Some(package) => format!("{named} ({} {})", package.name, package.version),
    };
    let host = format!("this listen-fire ({}) speaks {MAJOR}.0–{MAJOR}.{speaks_minor}", env!("CARGO_PKG_VERSION"));
    let version = raw.get("protocolVersion");
    let major = match version {
        Some(Js::Num(n)) => n.as_f64(),
        _ => None,
    };
    if let Some(version) = version.filter(|_| major.is_some_and(|m| m > MAJOR as f64)) {
        return Err(format!("{subject}: speaks adapter protocol {}; {host}. Upgrade listen-fire.", version.to_json()));
    }
    if major != Some(MAJOR as f64) {
        let got = version.map(Js::to_json).unwrap_or_else(|| "nothing".into());
        let module = if speaker.slot.is_some() { "module" } else { "adapter" };
        return Err(format!(
            "{subject}: protocolVersion: expected {MAJOR}, got {got} — this {module} targets an older adapter protocol; update it to protocol version {MAJOR}."
        ));
    }
    let minor = match raw.get("protocolMinor") {
        None => return Ok(()),
        Some(Js::Num(n)) => n.as_f64().filter(|m| m.fract() == 0.0 && *m >= 0.0),
        Some(_) => None,
    };
    let Some(minor) = minor else {
        let got = raw.get("protocolMinor").map(Js::to_json).unwrap_or_default();
        return Err(format!("{subject}: protocolMinor: expected a whole number, got {got}."));
    };
    if minor <= speaks_minor as f64 {
        return Ok(());
    }
    let stated = format!("{MAJOR}.{minor}");
    let older = speaker.package.as_ref().map_or("a version of it".to_string(), |p| format!("a {}", p.name));
    Err(format!(
        "{subject} speaks adapter protocol {stated}; {host}. Upgrade listen-fire to a release that speaks {stated} (the protocol's Changes list names it), or use {older} that speaks {MAJOR}.{speaks_minor} or lower."
    ))
}

/// What a method a slot gained within version 2 is called in a refusal:
/// `work.enqueueIfAbsent (adapter protocol 2.2)`.
pub fn method_with_minor(method: &str) -> String {
    match module_wire::envelope::minor_introducing(method) {
        Some(minor) => format!("{method} (adapter protocol 2.{minor})"),
        None => method.to_string(),
    }
}

/// The request header naming the module call a request was made for, as
/// `<number> <method>` (`17 createRecord`): on the request to a served module,
/// and on every request the module sends its vendor during that call.
pub const KIT_CALL_HEADER: &str = "x-listen-fire-kit-call";

/// Set to `1` by `listen-fire modules test` on the runs it starts, and by no
/// one else. Without it no module call is labelled and no request carries
/// `KIT_CALL_HEADER`, so every other run sends exactly what it always has.
pub const KIT_CALL_LABELS_ENV: &str = "LF_KIT_CALL_LABELS";

/// The label of a module call about to be made, under the kit only. The count
/// is the process's, so two calls in flight at once never share a number.
pub fn kit_call_label(method: &str) -> Option<String> {
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if std::env::var(KIT_CALL_LABELS_ENV).ok().as_deref() != Some("1") {
        return None;
    }
    Some(format!("{} {method}", CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1))
}

/// What a request carries beside its params: the one credential the
/// connection names, the install's settings, and the limits door the
/// module asks before each request to its provider (crate::limits_door).
pub struct Carried {
    pub credential: Option<serde_json::Value>,
    pub settings: Option<serde_json::Value>,
    pub host_limits: Option<serde_json::Value>,
    /// Where the install's inbound requests reach the module (`{ url }`).
    pub inbound: Option<serde_json::Value>,
    /// What a component's handle binds for this call (crate::state_lending);
    /// never part of the envelope.
    #[cfg(feature = "wasm")]
    pub state: Option<module_component::Lending>,
    /// What a component's handle lends of files for this call (crate::files_lending); never part of the envelope.
    #[cfg(feature = "wasm")]
    pub files: Option<module_component::FilesLending>,
    /// What a component's web requests for this call ask before they are sent (crate::request_gate);
    /// never part of the envelope. Every caller says whether they are counted: a missing gate is never read as "not counted".
    #[cfg(feature = "wasm")]
    pub requests: module_component::RequestLimits,
    /// The origin a component's call is lent by the credential it is made with
    /// (crate::externals::lent_to_a_call); never part of the envelope.
    #[cfg(feature = "wasm")]
    pub lent: Option<module_component::Origin>,
}

#[cfg(feature = "wasm")]
impl Carried {
    /// A call that carries nothing beside its params, its component's requests held as `requests` says.
    pub fn nothing_but(requests: module_component::RequestLimits) -> Carried {
        Carried { credential: None, settings: None, host_limits: None, inbound: None, state: None, files: None, requests, lent: None }
    }
}

/// What a step's call to a module holds while it runs: the cost lines of the answers it receives, and what the
/// run may still spend (`None`: the run has no cap), which each envelope the call sends carries.
struct Spending {
    lines: std::cell::RefCell<Vec<(String, f64)>>,
    remaining: Option<f64>,
}

tokio::task_local! {
    /// The scope of a step's call to a module (`spending`). Outside it nothing runs on a run's behalf.
    static SPEND: std::rc::Rc<Spending>;
}

/// The module's answer code for a call whose model ask was refused past the run's budget.
pub const BUDGET_SPENT_CODE: &str = "budget_spent";

/// Run `call` as a step of a run calls a module: the cost lines of the answers it receives are collected
/// (an answer's `cost`: label and microdollars), and the envelopes it sends carry `remaining` as `budget`
/// (`None`: the run has no cap). Outside this, a cost is dropped and no envelope carries a budget: nothing
/// runs on a run's behalf there.
pub async fn spending<T>(remaining: Option<f64>, call: impl std::future::Future<Output = T>) -> (T, Vec<(String, f64)>) {
    let scope = std::rc::Rc::new(Spending { lines: std::cell::RefCell::new(Vec::new()), remaining });
    let out = SPEND.scope(scope.clone(), call).await;
    let spent = scope.lines.borrow().clone();
    (out, spent)
}

fn record_cost(envelope: &Js) {
    let lines: Vec<(String, f64)> = envelope
        .get("cost")
        .and_then(Js::as_array)
        .into_iter()
        .flatten()
        .filter_map(|line| Some((line.get("label")?.as_str()?.to_string(), match line.get("microdollars")? { Js::Num(n) => n.as_f64()?, _ => return None })))
        .filter(|(_, micro)| crate::remote_slots::cost_line_microdollars(*micro).is_ok())
        .collect();
    if lines.is_empty() {
        return;
    }
    let _ = SPEND.try_with(|spend| spend.lines.borrow_mut().extend(lines));
}

pub struct Call<'a> {
    pub base_url: &'a str,
    /// The `Authorization` header's value, when the external authenticates.
    pub bearer: Option<&'a str>,
    pub team_id: &'a str,
    pub method: &'a str,
    /// The caller's cache scope (`cacheScopeId`): one per adapter instance.
    pub cache_scope_id: &'a str,
    pub params: serde_json::Value,
    /// How the call proves itself to the platform in front of the module.
    pub auth: Option<OutgoingAuth>,
    /// The call's label under the module test kit (`kit_call_label`), none otherwise.
    pub kit_label: Option<&'a str>,
}

/// Why a protocol call failed, by the TypeScript error it stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum RpcError {
    /// `fetch` itself failed: nothing answered.
    Unreachable(String),
    /// The call reached a module, which ended it without its answer: a module run in this process ran out
    /// its time, was stopped or trapped; a module served as its own process was sent the request and did
    /// not answer within the time limit. A write may have been applied.
    Unanswered(String),
    /// `RemoteTransportError`: a non-2xx answer.
    Transport { status: u16, method: String },
    /// `RemoteProtocolError`: the server's `{ ok: false, error }`.
    /// `refusal` is the error's `refusal` member as the module sent it; the
    /// host hands the engine what has the stated shape (`refusal_kind`, and
    /// `remote.rs` `refusal_detail`), and the engine decides what a program
    /// handles.
    Protocol { code: String, message: String, method: String, refusal: Option<Js> },
    /// `RemoteResponseShapeError`: an answer that is not the protocol's.
    Shape(String),
    /// An answer longer than lf.yaml's `maxAnswerBytes`: refused without being read, or cut as it came.
    /// `sent`: the request had reached the module, so, as with a lost answer, a write may have been applied.
    AnswerTooLarge { module: String, method: String, limit: u64, sent: bool },
}

/// The name of the failure of a module's answer past `maxAnswerBytes`.
pub const ANSWER_TOO_LARGE_NAME: &str = "ModuleAnswerTooLarge";

/// The kind of a module's refusal: non empty text, in an object. Anything else
/// is no refusal.
pub fn refusal_kind(refusal: &Js) -> Option<&str> {
    refusal.get("kind").and_then(Js::as_str).filter(|kind| !kind.is_empty())
}

impl RpcError {
    /// The module answered `budget_spent`.
    pub fn is_budget_spent(&self) -> bool {
        matches!(self, RpcError::Protocol { code, .. } if code == BUDGET_SPENT_CODE)
    }

    pub fn message(&self) -> String {
        match self {
            RpcError::Unreachable(message) | RpcError::Unanswered(message) | RpcError::Shape(message) => message.clone(),
            RpcError::Transport { status, method } => format!("Remote adapter transport error (HTTP {status}) for method \"{method}\""),
            RpcError::Protocol { code, message, method, refusal } => match refusal.as_ref().and_then(refusal_kind) {
                Some(kind) => format!("Remote adapter error for method \"{method}\": {code} ({kind}) — {message}"),
                None => format!("Remote adapter error for method \"{method}\": {code} — {message}"),
            },
            RpcError::AnswerTooLarge { module, method, limit, .. } => format!(
                "\"{module}\" answered {method} with more than {limit} bytes, the most one answer may be (lf.yaml's maxAnswerBytes). Read fewer records at a time (a LIMIT, a narrower WHERE), or raise maxAnswerBytes."
            ),
        }
    }

    /// The TypeScript error's `name`.
    pub fn name(&self) -> &'static str {
        match self {
            RpcError::Unreachable(_) | RpcError::Unanswered(_) => "TypeError",
            RpcError::Transport { .. } => "RemoteTransportError",
            RpcError::Protocol { .. } => "RemoteProtocolError",
            RpcError::Shape(_) => "RemoteResponseShapeError",
            RpcError::AnswerTooLarge { .. } => ANSWER_TOO_LARGE_NAME,
        }
    }

    /// The HTTP status a transport error carries.
    pub fn status(&self) -> Option<u16> {
        match self {
            RpcError::Transport { status, .. } => Some(*status),
            _ => None,
        }
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl From<RpcError> for String {
    fn from(error: RpcError) -> String {
        error.message()
    }
}

/// One protocol call: its `result`, or why it failed. With a module's
/// declared credential it carries it (the request's `credential`), and the
/// answer's `credentialUpdate` comes back beside the result — read on a
/// failed answer too, since a rotated refresh token must be stored either way.
/// A call's answer, and what rode beside it: a `credentialUpdate`, and the
/// provider's throttle (`retryAfter`, here in milliseconds).
pub struct Answered {
    pub answer: Result<Js, RpcError>,
    pub update: Option<Js>,
    pub retry_after_ms: Option<u64>,
    /// The requests to outside systems the call made, for the run it is made in (crate::run_requests): what a
    /// served module's answer states, one when it states none, none when the request never reached it. A
    /// component's are counted by the host as it sends them, so its answer's own number is not read.
    pub requests: u64,
}

pub async fn post_rpc_carrying(call: Call<'_>, carried: Carried) -> Answered {
    let mut beside = Beside::default();
    let (method, base_url, limit) = (call.method.to_string(), call.base_url.to_string(), crate::module_hosts::call_timeout());
    // A call that outlasts the limit fails as an unreachable one does, and the run's own retry and failure
    // path takes it from there. Once its request was sent, the module may have acted on it: `Unanswered`.
    let answer = match tokio::time::timeout(limit, post(call, carried, &mut beside)).await {
        Ok(answer) => answer,
        Err(_) => Err(not_answered_within(&base_url, &method, limit, beside.sent)),
    };
    // The host takes the module's word for its number, as it takes the rest of its answer.
    let requests = beside.requests.unwrap_or(u64::from(beside.sent));
    Answered { answer, update: beside.update, retry_after_ms: beside.retry_after_ms, requests }
}

/// An answer past lf.yaml's `maxAnswerBytes`, to a request that was `sent` or not.
fn answer_too_large(module: &str, method: &str, sent: bool) -> RpcError {
    RpcError::AnswerTooLarge { module: module.to_owned(), method: method.to_owned(), limit: crate::module_hosts::answer_limit(), sent }
}

fn not_answered_within(base_url: &str, method: &str, limit: std::time::Duration, sent: bool) -> RpcError {
    let message = format!(
        "Remote adapter at {base_url} did not answer \"{method}\" within {} (lf.yaml's `callTimeout` allows longer)",
        crate::module_hosts::seconds(limit)
    );
    if sent { RpcError::Unanswered(message) } else { RpcError::Unreachable(message) }
}

/// A module run in this process, as its errors and its log lines name it.
#[cfg(feature = "wasm")]
pub struct Module<'a> {
    /// Its external's name (`airtable`).
    pub name: &'a str,
    /// The package it runs (`@lf/airtable`), as serve-module's log lines name it.
    pub package: &'a str,
}

/// The same call to a module run in this process as a WebAssembly
/// component: the same envelope in, the same answer read. A trap, or a call
/// past `callTimeout`, fails as an unreachable process does; after a trap the
/// module starts afresh on the next call.
#[cfg(feature = "wasm")]
pub async fn call_component_carrying(component: &module_component::ComponentModule, module: Module<'_>, call: Call<'_>, mut carried: Carried) -> Answered {
    let mut beside = Beside::default();
    let lending = carried.state.take().unwrap_or_else(|| module_component::Lending::refusing("this call lends no module state"));
    let files = carried.files.take().unwrap_or_else(|| module_component::FilesLending::not_lent(call.method));
    let limits = carried.requests.clone();
    let lent = carried.lent.take();
    let body = request_body(&call, carried).to_string();
    let header = call.kit_label.and_then(|label| Some((module_component::HeaderName::from_static(KIT_CALL_HEADER), module_component::HeaderValue::from_str(label).ok()?)));
    let calling = module_component::Calling { tenant: call.team_id, envelope: body.as_bytes(), header, lending, files, limits, lent };
    let answer = component_answer(&module, &call, component.call_with(calling).await, &mut beside);
    for line in component.take_logs() {
        log_line(&module, &line.level, &line.message);
    }
    crate::module_log::call_taken();
    Answered { answer, update: beside.update, retry_after_ms: beside.retry_after_ms, requests: 0 }
}

/// What a component's call ended with, read.
#[cfg(feature = "wasm")]
fn component_answer(module: &Module<'_>, call: &Call<'_>, called: Result<Vec<u8>, module_component::ComponentError>, beside: &mut Beside) -> Result<Js, RpcError> {
    match called {
        Ok(bytes) => read_component_answer(module, call, &bytes, beside),
        Err(module_component::ComponentError::FailedAfterReadCutShort { answer, cut }) => failed_after_cut_short(module, call, answer.as_bytes(), &cut, beside),
        Err(error) => Err(component_fault(module, call.method, error)),
    }
}

/// A component's answer, measured against `maxAnswerBytes` before it is read. The component ran the call
/// whatever it answered, so one past the limit is a write that may have been applied.
#[cfg(feature = "wasm")]
fn read_component_answer(module: &Module<'_>, call: &Call<'_>, answer: &[u8], beside: &mut Beside) -> Result<Js, RpcError> {
    if answer.len() as u64 > crate::module_hosts::answer_limit() {
        return Err(answer_too_large(module.package, call.method, true));
    }
    read_answer(call, answer, beside)
}

/// As serve-module writes a module's log: one JSON line each, on stderr.
#[cfg(feature = "wasm")]
fn log_line(module: &Module<'_>, level: &str, message: &str) {
    module_log(module.package, level, message);
}

/// One line a module logged, as serve-module writes it; a role module's lines go the same way.
#[cfg(feature = "wasm")]
pub fn module_log(module: &str, level: &str, message: &str) {
    crate::module_log::write(json!({ "level": level, "module": module, "message": message }).to_string());
}

/// A component's failure as the fault a module process that crashed, failed
/// to start or did not answer gives, so the run retries as it would. A call
/// that ended without the module's answer is `Unanswered`: a write may have
/// been applied. A trap's backtrace goes to the log, not into the run's error. A call that answered
/// success after a file it was reading was cut short is a failure of its own: for a write it is the
/// kind the module's own "may have applied" error is, since the module may have sent the short file
/// on; for any other method an ordinary module failure.
#[cfg(feature = "wasm")]
fn component_fault(module: &Module<'_>, method: &str, error: module_component::ComponentError) -> RpcError {
    use module_component::ComponentError;
    let name = module.name;
    match error {
        ComponentError::TimedOut(limit) => {
            RpcError::Unanswered(format!("module \"{name}\" did not answer \"{method}\" within {} (lf.yaml's `callTimeout` allows longer)", crate::module_hosts::seconds(limit)))
        }
        ComponentError::WaitedOut(limit) => RpcError::Unreachable(format!(
            "module \"{name}\" was not sent \"{method}\": the call waited its turn at the module and the time ran out ({})",
            crate::module_hosts::seconds(limit)
        )),
        ComponentError::NotSent(why) => RpcError::Unreachable(format!("module \"{name}\" was not sent \"{method}\": it was waiting for its turn when its copy stopped ({why})")),
        ComponentError::Busy { running, waiting } => {
            RpcError::Unreachable(format!("module \"{name}\" is busy: {running} calls are running and {waiting} are waiting, the most that may wait; \"{method}\" was not sent to it"))
        }
        ComponentError::Crashed(trap) => {
            log_line(module, "error", &format!("crashed during \"{method}\": {trap}"));
            RpcError::Unanswered(format!("module \"{name}\" crashed during \"{method}\" (its log has the trace); it starts afresh on the next call"))
        }
        ComponentError::Load(why) => RpcError::Unreachable(format!("module \"{name}\" could not be loaded: {why}")),
        // Set only for a role module in the kit's project, which no adapter call reaches.
        ComponentError::Unrecorded(why) => RpcError::Unanswered(format!("module \"{name}\" during \"{method}\": {why}")),
        ComponentError::ReadCutShort(cut) | ComponentError::FailedAfterReadCutShort { cut, .. } => {
            use module_wire::envelope::{ADAPTER_ERROR_CODE, WRITE_MAY_HAVE_APPLIED_CODE};
            let code = if crate::remote::WRITE_METHODS.contains(&method) { WRITE_MAY_HAVE_APPLIED_CODE } else { ADAPTER_ERROR_CODE };
            RpcError::Protocol { code: code.to_owned(), message: cut_short_text(name, &cut), method: method.to_owned(), refusal: None }
        }
        ComponentError::OutOfMemory(most) => RpcError::Unanswered(format!(
            "module \"{name}\" asked for more memory during \"{method}\" than the {most} bytes one copy of it may have; it starts afresh on the next call"
        )),
    }
}

#[cfg(feature = "wasm")]
fn cut_short_text(module: &str, cut: &module_component::CutShort) -> String {
    cut.said_for(&format!("\"{module}\""))
}

/// A call that answered a failure of its own after a read it made was cut short. The module's own
/// typed outcomes stand: "not applied" is what its vendor answered, and "may have applied" is already the
/// cautious kind. Any other failure of a write, whatever its shape, becomes "may have applied", since the
/// module may have sent the short file on before it failed; its own text stays, with the cut after it. Any
/// other method keeps its failure.
#[cfg(feature = "wasm")]
fn failed_after_cut_short(module: &Module<'_>, call: &Call<'_>, answer: &[u8], cut: &module_component::CutShort, beside: &mut Beside) -> Result<Js, RpcError> {
    let read = read_component_answer(module, call, answer, beside);
    if !crate::remote::WRITE_METHODS.contains(&call.method) {
        return read;
    }
    let failure = read.err().unwrap_or_else(|| RpcError::Shape(format!("module \"{}\" answered \"{}\" with a success after a failure", module.name, call.method)));
    Err(write_failure_after_cut_short(module.name, call.method, cut, failure))
}

/// What a write's failure is after a read of it was cut short: the module's typed outcome, else "may have applied".
#[cfg(feature = "wasm")]
fn write_failure_after_cut_short(module: &str, method: &str, cut: &module_component::CutShort, failure: RpcError) -> RpcError {
    use module_wire::envelope::{WRITE_MAY_HAVE_APPLIED_CODE, WRITE_NOT_APPLIED_CODE};
    let may_have_applied = |message: String, refusal: Option<Js>| RpcError::Protocol {
        code: WRITE_MAY_HAVE_APPLIED_CODE.to_owned(),
        message: format!("{message}; {}", cut_short_text(module, cut)),
        method: method.to_owned(),
        refusal,
    };
    match failure {
        RpcError::Protocol { code, message, method, refusal } if code == WRITE_NOT_APPLIED_CODE || code == WRITE_MAY_HAVE_APPLIED_CODE => RpcError::Protocol { code, message, method, refusal },
        RpcError::Protocol { message, refusal, .. } => may_have_applied(message, refusal),
        RpcError::Unreachable(message) | RpcError::Unanswered(message) | RpcError::Shape(message) => may_have_applied(message, None),
        too_large @ RpcError::AnswerTooLarge { .. } => may_have_applied(too_large.message(), None),
        RpcError::Transport { status, .. } => may_have_applied(format!("module \"{module}\" answered \"{method}\" with status {status}"), None),
    }
}

#[derive(Default)]
struct Beside {
    update: Option<Js>,
    retry_after_ms: Option<u64>,
    /// The request reached the connection to the module: a call that goes unanswered after it may have been acted on.
    sent: bool,
    /// The requests the answer states its call made (`requests`), when it states a whole number.
    requests: Option<u64>,
}

/// The request envelope's headers: the content type, the calling team, the
/// module's own secret, and the install's outgoing auth.
pub async fn envelope_headers(team_id: &str, bearer: Option<&str>, auth: Option<&OutgoingAuth>) -> Result<Vec<(String, String)>, String> {
    let mut headers = vec![("content-type".to_string(), "application/json".to_string()), (ADAPTER_TEAM_HEADER.to_string(), team_id.to_string())];
    if let Some(secret) = bearer {
        headers.push(("authorization".into(), format!("Bearer {secret}")));
    }
    if let Some(auth) = auth {
        let header = auth.header(&headers).await?;
        headers.push(header);
    }
    Ok(headers)
}

/// The request envelope a call sends.
fn request_body(call: &Call<'_>, carried: Carried) -> serde_json::Value {
    let mut body = json!({
        "protocolVersion": PROTOCOL_VERSION,
        "method": call.method,
        "cacheScopeId": call.cache_scope_id,
        "params": call.params,
    });
    for (key, value) in [("credential", carried.credential), ("settings", carried.settings), ("hostLimits", carried.host_limits), ("inbound", carried.inbound)] {
        if let Some(value) = value {
            body[key] = value;
        }
    }
    if let Ok(remaining) = SPEND.try_with(|spend| spend.remaining) {
        body["budget"] = json!({ "remainingMicrodollars": remaining });
    }
    body
}

async fn post(call: Call<'_>, carried: Carried, beside: &mut Beside) -> Result<Js, RpcError> {
    let unreachable = |e: &dyn std::fmt::Display| {
        RpcError::Unreachable(format!("Remote adapter at {} could not be reached for method \"{}\": {e}", call.base_url, call.method))
    };
    let body = request_body(&call, carried);
    let mut headers = envelope_headers(call.team_id, call.bearer, call.auth.as_ref()).await.map_err(|e| unreachable(&e))?;
    if let Some(label) = call.kit_label {
        headers.push((KIT_CALL_HEADER.to_string(), label.to_string()));
    }
    let limit = crate::module_hosts::answer_limit();
    let posting = crate::module_transport::Posting { base_url: call.base_url, headers: &headers, body: body.to_string().into_bytes(), sent: &mut beside.sent, bound: Some(limit) };
    let answer = match crate::module_transport::post_noting_sent(posting).await {
        Ok(answer) => answer,
        Err(crate::module_transport::Failure::OverTheBound { .. }) => return Err(answer_too_large(call.base_url, call.method, beside.sent)),
        Err(failure) => return Err(unreachable(&String::from(failure))),
    };
    if !(200..300).contains(&answer.status) {
        return Err(RpcError::Transport { status: answer.status, method: call.method.to_string() });
    }
    read_answer(&call, &answer.body, beside)
}

/// A module answer's `retryAfter`, read as every named wait is (`named_wait_ms`): none when it
/// names none (absent or null). Nobody is here to be told one that cannot be read, and the module
/// did ask for a wait: logged, and the least.
fn retry_after_ms(call: &Call<'_>, seconds: Option<&Js>) -> Option<u64> {
    let say = || {
        let shown = seconds.map_or_else(String::new, Js::to_json);
        eprintln!("listen-fire: module \"{}\" answered \"{}\" with a retryAfter that cannot be read ({shown}): taken as the least wait, 1s", call.base_url, call.method);
    };
    crate::limiter::named_wait_or_least_ms(crate::limiter::NamedWait::Seconds(seconds), crate::limiter::ReadingWait { now_ms: crate::limiter::now_ms(), say }).map(i64::unsigned_abs)
}

/// The module's answer envelope: its result or its error, with what it
/// says beside them (a credential update, a throttle, a cost) kept.
fn read_answer(call: &Call<'_>, bytes: &[u8], beside: &mut Beside) -> Result<Js, RpcError> {
    let envelope = Js::parse(bytes).map_err(|e| {
        RpcError::Shape(format!("Remote adapter \"{}\" answered \"{}\" with a body that is not JSON: {e}", call.base_url, call.method))
    })?;
    beside.update = envelope.get("credentialUpdate").cloned();
    beside.retry_after_ms = retry_after_ms(call, envelope.get("retryAfter"));
    record_cost(&envelope);
    beside.requests = module_wire::envelope::answered_requests(&envelope);
    match envelope.get("ok") {
        Some(Js::Bool(true)) => Ok(envelope.get("result").cloned().unwrap_or(Js::Null)),
        Some(Js::Bool(false)) => {
            let error = envelope.get("error");
            let field = |k: &str| error.and_then(|e| e.get(k)).and_then(Js::as_str);
            match (field("code"), field("message")) {
                (Some(code), Some(message)) => {
                    let refusal = error.and_then(|e| e.get(module_wire::envelope::REFUSAL_MEMBER)).cloned();
                    Err(RpcError::Protocol { code: code.to_string(), message: message.to_string(), method: call.method.to_string(), refusal })
                }
                _ => Err(RpcError::Shape(shape_error(call.method, call.base_url, &envelope, "error: expected { code, message }"))),
            }
        }
        _ => Err(RpcError::Shape(shape_error(call.method, call.base_url, &envelope, "ok: expected true or false"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The handle compares a module's file value whole against the readable set, so the set holds each
    /// file as the envelope carries it: taken out of the serialised envelope, the value is in the set.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_file_value_taken_out_of_the_envelope_the_module_receives_is_in_the_readable_set() {
        let file = json!({ "__brand": "FileRef", "name": "a.txt", "contentType": "text/plain", "size": 3, "source": { "ownerAdapterType": "document-store", "handle": "lf-files:movement-files/local/x/a.txt" }, "url": "http://127.0.0.1:1/files/x" });
        let params = json!({ "fields": { "Docs": [{ "deeper": { "file": file } }] }, "parentLinks": [] });
        let call = Call { base_url: "x", bearer: None, team_id: "local", method: "createRecord", cache_scope_id: "s", params: params.clone(), auth: None, kit_label: None };
        let envelope = request_body(&call, Carried::nothing_but(module_component::RequestLimits::NotCounted)).to_string();
        let received: serde_json::Value = serde_json::from_str(&envelope).unwrap();
        let taken_out = received["params"]["fields"]["Docs"][0]["deeper"]["file"].clone();
        assert_eq!(crate::files_lending::file_values(&params), vec![taken_out]);
    }

    #[test]
    fn an_answer_past_the_limit_is_named_and_says_what_to_raise() {
        let error = RpcError::AnswerTooLarge { module: "@lf/airtable".into(), method: "getRelated".into(), limit: 16_777_216, sent: true };
        assert_eq!(error.name(), "ModuleAnswerTooLarge");
        assert_eq!(
            error.message(),
            "\"@lf/airtable\" answered getRelated with more than 16777216 bytes, the most one answer may be (lf.yaml's maxAnswerBytes). Read fewer records at a time (a LIMIT, a narrower WHERE), or raise maxAnswerBytes."
        );
        assert!(matches!(crate::remote::CallFailure::from(error), crate::remote::CallFailure::Adapter { code: None, name: Some(name), .. } if name == "ModuleAnswerTooLarge"));
    }

    /// How a failed write reads to the run: as the module's code says, or "may have applied" after a lost answer.
    fn write_outcome(error: RpcError) -> Option<crate::segment::WriteOutcome> {
        crate::segment::WriteOutcome::of_failed("createRecord", &crate::remote::CallFailure::from(error))
    }

    /// A served module that declares an answer longer than maxAnswerBytes after its request was sent: the write
    /// may have been applied, as after a lost answer, and the failure keeps its name and text.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_served_modules_write_answered_past_the_limit_may_have_applied() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let answered = tokio::task::LocalSet::new().block_on(&runtime, async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://127.0.0.1:{}/rpc", listener.local_addr().unwrap().port());
            tokio::task::spawn_local(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0u8; 65536]).await;
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5000000000\r\n\r\n").await;
            });
            let call = Call { base_url: &url, bearer: None, team_id: "local", method: "createRecord", cache_scope_id: "s", params: json!({}), auth: None, kit_label: None };
            post_rpc_carrying(call, Carried::nothing_but(module_component::RequestLimits::NotCounted)).await
        });
        let error = answered.answer.unwrap_err();
        assert_eq!(error.name(), ANSWER_TOO_LARGE_NAME);
        assert!(error.message().contains("the most one answer may be (lf.yaml's maxAnswerBytes)"), "{error:?}");
        assert_eq!(write_outcome(error), Some(crate::segment::WriteOutcome::MayHaveApplied));
    }

    /// A component's answer past maxAnswerBytes: the component ran the write, so it may have been applied.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_components_write_answered_past_the_limit_may_have_applied() {
        let airtable = Module { name: "airtable", package: "@lf/airtable" };
        let call = Call { base_url: "x", bearer: None, team_id: "local", method: "createRecord", cache_scope_id: "s", params: json!({}), auth: None, kit_label: None };
        let past = vec![b' '; crate::module_hosts::answer_limit() as usize + 1];
        let error = component_answer(&airtable, &call, Ok(past), &mut Beside::default()).unwrap_err();
        assert_eq!(error.name(), ANSWER_TOO_LARGE_NAME);
        assert_eq!(write_outcome(error), Some(crate::segment::WriteOutcome::MayHaveApplied));
    }

    /// A component's failure after a read cut short is measured as its success is: past maxAnswerBytes a
    /// read fails by the limit's name, and a write may have been applied.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_components_failure_after_a_read_cut_short_is_measured_too() {
        use module_component::{ComponentError, CutKind, CutShort};
        let airtable = Module { name: "airtable", package: "@lf/airtable" };
        let failed = || ComponentError::FailedAfterReadCutShort {
            answer: " ".repeat(crate::module_hosts::answer_limit() as usize + 1),
            cut: CutShort { file: "a.csv".into(), reason: "the disk failed".into(), kind: CutKind::StoreFailed },
        };
        let call = |method| Call { base_url: "x", bearer: None, team_id: "local", method, cache_scope_id: "s", params: json!({}), auth: None, kit_label: None };
        let read = component_answer(&airtable, &call("records.list"), Err(failed()), &mut Beside::default()).unwrap_err();
        assert_eq!(read.name(), ANSWER_TOO_LARGE_NAME, "{read:?}");
        let write = component_answer(&airtable, &call("createRecord"), Err(failed()), &mut Beside::default()).unwrap_err();
        assert!(write.message().contains("the most one answer may be (lf.yaml's maxAnswerBytes)"), "{write:?}");
        assert_eq!(write_outcome(write), Some(crate::segment::WriteOutcome::MayHaveApplied));
    }

    /// A served module's call past its limit is `Unanswered` once its request was sent, and `Unreachable`
    /// before: a write that never reached the module is not marked.
    #[test]
    fn a_served_modules_timeout_is_unanswered_only_when_its_request_was_sent() {
        let limit = std::time::Duration::from_secs(1);
        assert!(matches!(not_answered_within("http://127.0.0.1:1/", "createRecord", limit, true), RpcError::Unanswered(_)));
        assert!(matches!(not_answered_within("http://127.0.0.1:1/", "createRecord", limit, false), RpcError::Unreachable(_)));
    }

    /// A step's call sends the run's budget; a call made at any other time sends none (a poll, a webhook's
    /// set up, a probe by `check`), so what it asks is answered and charged to no run.
    #[cfg(feature = "wasm")]
    #[test]
    fn step_budget_rides_the_envelope_only_inside_a_step() {
        let call = Call { base_url: "x", bearer: None, team_id: "local", method: "describe", cache_scope_id: "s", params: json!({}), auth: None, kit_label: None };
        let carried = || Carried::nothing_but(module_component::RequestLimits::NotCounted);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let (capped, _) = runtime.block_on(spending(Some(800.0), async { request_body(&call, carried()) }));
        assert_eq!(capped["budget"], json!({ "remainingMicrodollars": 800.0 }));
        let (uncapped, _) = runtime.block_on(spending(None, async { request_body(&call, carried()) }));
        assert_eq!(uncapped["budget"], json!({ "remainingMicrodollars": null }));
        assert!(request_body(&call, carried()).get("budget").is_none());
    }

    /// The cost limit where a module's answer reports what it spent: a line past the most one may be,
    /// negative, unlabelled or not a number is dropped; the others are spent.
    #[test]
    fn an_answers_cost_line_past_the_limit_is_dropped() {
        let envelope = Js::parse(
            br#"{"ok":true,"cost":[{"label":"ocr","microdollars":5},{"label":"ocr","microdollars":1e30},{"label":"ocr","microdollars":-5},{"microdollars":5},{"label":"ocr","microdollars":"5"},{"label":"vision","microdollars":1000000000000}]}"#,
        )
        .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let ((), spent) = runtime.block_on(spending(None, async { record_cost(&envelope) }));
        assert_eq!(spent, vec![("ocr".to_owned(), 5.0), ("vision".to_owned(), 1e12)]);
    }

    /// module-wire carries its own copy of the parser's key order (it does
    /// not depend on the parser, so it releases on its own); the two must
    /// agree on every key.
    #[test]
    fn module_wire_orders_object_keys_as_the_parser_does() {
        let keys = ["b", "10", "a", "2", "01", "4294967295", "4294967294", "0", "-1", "1.5", "", " 3", "9", "c", "007", "4294967296"];
        let mut wire: indexmap::IndexMap<String, ()> = keys.iter().map(|k| (k.to_string(), ())).collect();
        let mut parser = wire.clone();
        module_wire::json::object_key_order(&mut wire);
        movement_parser::util::js::object_key_order(&mut parser);
        assert_eq!(wire.keys().collect::<Vec<_>>(), parser.keys().collect::<Vec<_>>());
    }

    /// A component's crash and timeout are the fault a crashed module
    /// process gives: unreachable, so the run retries them alike.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_components_crash_and_timeout_are_a_crashed_processs_fault() {
        use crate::credential_calls::SendError;
        use crate::externals::Unanswered;
        use module_component::ComponentError;
        let airtable = Module { name: "airtable", package: "@lf/airtable" };
        let process_crashed = RpcError::Unreachable("Remote adapter at http://127.0.0.1:1 could not be reached for method \"describe\": connection refused".into());
        let unanswered = |fault: RpcError| Unanswered::of(SendError::Rpc(fault));
        assert!(matches!(unanswered(process_crashed), Unanswered::Unreachable(_)));
        let crashed = component_fault(&airtable, "describe", ComponentError::Crashed("wasm trap: unreachable\nwasm backtrace:\n    0: 0x1234 - <unknown>!abort".into()));
        assert_eq!(
            unanswered(crashed),
            Unanswered::Unreachable("module \"airtable\" crashed during \"describe\" (its log has the trace); it starts afresh on the next call".into())
        );
        let timed_out = component_fault(&airtable, "describe", ComponentError::TimedOut(std::time::Duration::from_secs(30)));
        assert_eq!(
            unanswered(timed_out),
            Unanswered::Unreachable("module \"airtable\" did not answer \"describe\" within 30s (lf.yaml's `callTimeout` allows longer)".into())
        );
        let out_of_memory = component_fault(&airtable, "describe", ComponentError::OutOfMemory(module_component::MEMORY_LIMIT));
        assert_eq!(
            unanswered(out_of_memory),
            Unanswered::Unreachable("module \"airtable\" asked for more memory during \"describe\" than the 1073741824 bytes one copy of it may have; it starts afresh on the next call".into())
        );
    }

    /// A call never sent to the module is not one that may have applied: it reads as not reached, for a write too.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_call_never_sent_to_a_module_reads_as_not_reached() {
        use module_component::ComponentError;
        let airtable = Module { name: "airtable", package: "@lf/airtable" };
        for failed in [ComponentError::Busy { running: 8, waiting: 32 }, ComponentError::WaitedOut(std::time::Duration::from_secs(3)), ComponentError::NotSent("listen-fire stopped this copy of the module".into())] {
            let fault = component_fault(&airtable, "createRecord", failed.clone());
            assert!(matches!(&fault, RpcError::Unreachable(text) if text.contains("was not sent \"createRecord\"") || text.contains("is busy")), "{failed:?}: {fault:?}");
        }
    }

    /// A read the host cut short fails the call that then answered success: as the module's own
    /// "may have applied" error for a write, as an ordinary module failure for any other method.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_read_cut_short_fails_a_write_as_may_have_applied_and_any_other_call_as_a_plain_failure() {
        use module_component::{ComponentError, CutKind, CutShort};
        let airtable = Module { name: "airtable", package: "@lf/airtable" };
        let cut = || ComponentError::ReadCutShort(CutShort { file: "a.csv".into(), reason: "the disk failed".into(), kind: CutKind::StoreFailed });
        let text = "the file \"a.csv\" was cut short while \"airtable\" read it: the disk failed";
        for (method, code) in [("createRecord", "write_may_have_applied"), ("updateRecord", "write_may_have_applied"), ("records.list", "adapter_error")] {
            match component_fault(&airtable, method, cut()) {
                RpcError::Protocol { code: failed, message, method: named, refusal } => {
                    assert_eq!((failed.as_str(), message.as_str(), named.as_str(), refusal), (code, text, method, None), "{method}");
                }
                other => panic!("{method}: {other:?}"),
            }
        }
    }

    /// An upload the host cut at the call's total reaches the caller as the same fault: a write may have
    /// applied (part of the body reached the vendor), any other method fails plainly, and the text names the host.
    #[cfg(feature = "wasm")]
    #[test]
    fn an_upload_cut_by_the_limit_fails_a_write_as_may_have_applied_and_names_the_host() {
        use module_component::{ComponentError, CutKind, CutShort};
        let airtable = Module { name: "airtable", package: "@lf/airtable" };
        let cut = || ComponentError::ReadCutShort(CutShort { file: "api.airtable.com".into(), reason: "this call moved 1073741824 bytes of files, the most one call may".into(), kind: CutKind::UploadLimit });
        let text = "the body of a request to api.airtable.com was cut short while \"airtable\" sent it: this call moved 1073741824 bytes of files, the most one call may";
        for (method, code) in [("createRecord", "write_may_have_applied"), ("records.list", "adapter_error")] {
            match component_fault(&airtable, method, cut()) {
                RpcError::Protocol { code: failed, message, .. } => assert_eq!((failed.as_str(), message.as_str()), (code, text), "{method}"),
                other => panic!("{method}: {other:?}"),
            }
        }
    }

    /// A call that failed on its own after a read of it was cut short: a write's plain failure is "may have
    /// applied" with the module's text kept, its typed outcomes stand, and any other method keeps its failure.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_failure_after_a_read_cut_short_is_may_have_applied_for_a_write_unless_the_module_typed_it() {
        use module_component::{CutKind, CutShort};
        let airtable = Module { name: "airtable", package: "@lf/airtable" };
        let cut = CutShort { file: "a.csv".into(), reason: "the disk failed".into(), kind: CutKind::StoreFailed };
        let failure = |method: &str, code: &str| {
            let call = Call { base_url: "x", bearer: None, team_id: "local", method, cache_scope_id: "s", params: serde_json::Value::Null, auth: None, kit_label: None };
            let body = format!(r#"{{"ok":false,"error":{{"code":"{code}","message":"the vendor said no"}}}}"#);
            match failed_after_cut_short(&airtable, &call, body.as_bytes(), &cut, &mut Beside::default()) {
                Err(RpcError::Protocol { code, message, .. }) => (code, message),
                other => panic!("{method} {code}: {other:?}"),
            }
        };
        let text = "the vendor said no; the file \"a.csv\" was cut short while \"airtable\" read it: the disk failed";
        assert_eq!(failure("createRecord", "module_error"), ("write_may_have_applied".to_owned(), text.to_owned()));
        assert_eq!(failure("updateRecord", "adapter_error"), ("write_may_have_applied".to_owned(), text.to_owned()));
        assert_eq!(failure("createRecord", "write_not_applied"), ("write_not_applied".to_owned(), "the vendor said no".to_owned()));
        assert_eq!(failure("createRecord", "write_may_have_applied"), ("write_may_have_applied".to_owned(), "the vendor said no".to_owned()));
        assert_eq!(failure("records.list", "module_error"), ("module_error".to_owned(), "the vendor said no".to_owned()));
    }

    /// A write's answer after a cut short read whose error has a bad shape is "may have applied" too, so a rerun
    /// is not silent; and no failure of any shape leaves a write as anything but the module's typed outcome or that.
    #[cfg(feature = "wasm")]
    #[test]
    fn every_failure_of_a_write_after_a_read_cut_short_is_typed_or_may_have_applied() {
        use module_component::{CutKind, CutShort};
        let airtable = Module { name: "airtable", package: "@lf/airtable" };
        let cut = CutShort { file: "a.csv".into(), reason: "the disk failed".into(), kind: CutKind::StoreFailed };
        let call = Call { base_url: "x", bearer: None, team_id: "local", method: "createRecord", cache_scope_id: "s", params: serde_json::Value::Null, auth: None, kit_label: None };
        let malformed = br#"{"ok":false,"error":{"message":"no code here"}}"#;
        match failed_after_cut_short(&airtable, &call, malformed, &cut, &mut Beside::default()) {
            Err(RpcError::Protocol { code, message, .. }) => {
                assert_eq!(code, "write_may_have_applied");
                assert!(message.ends_with("the file \"a.csv\" was cut short while \"airtable\" read it: the disk failed"), "{message}");
            }
            other => panic!("{other:?}"),
        }
        for body in [&b"not json"[..], br#"{"ok":"maybe"}"#, br#"{"ok":true,"result":1}"#] {
            assert!(matches!(failed_after_cut_short(&airtable, &call, body, &cut, &mut Beside::default()), Err(RpcError::Protocol { code, .. }) if code == "write_may_have_applied"), "{}", String::from_utf8_lossy(body));
        }
        let every = [
            RpcError::Unreachable("u".into()),
            RpcError::Unanswered("a".into()),
            RpcError::Transport { status: 502, method: "createRecord".into() },
            RpcError::Protocol { code: "module_error".into(), message: "p".into(), method: "createRecord".into(), refusal: None },
            RpcError::Protocol { code: "write_not_applied".into(), message: "p".into(), method: "createRecord".into(), refusal: None },
            RpcError::Protocol { code: "write_may_have_applied".into(), message: "p".into(), method: "createRecord".into(), refusal: None },
            RpcError::Shape("s".into()),
        ];
        for failure in every {
            match write_failure_after_cut_short("airtable", "createRecord", &cut, failure) {
                RpcError::Protocol { code, .. } => assert!(code == "write_not_applied" || code == "write_may_have_applied", "{code}"),
                other => panic!("{other:?}"),
            }
        }
    }

    const LF: &str = env!("CARGO_PKG_VERSION");

    fn manifest(json: &str) -> Js {
        Js::parse(json.as_bytes()).unwrap()
    }

    fn slack(package: bool) -> Speaker<'static> {
        Speaker {
            name: "slack",
            slot: None,
            package: package.then(|| Package { name: "@listen-fire/slack".into(), version: "0.13.1".into() }),
        }
    }

    #[test]
    fn an_unstated_minor_and_every_minor_up_to_this_lfs_pass() {
        for raw in [r#"{"protocolVersion":2}"#, r#"{"protocolVersion":2,"protocolMinor":0}"#, r#"{"protocolVersion":2,"protocolMinor":1}"#, r#"{"protocolVersion":2,"protocolMinor":2}"#, r#"{"protocolVersion":2,"protocolMinor":3}"#, r#"{"protocolVersion":2,"protocolMinor":4}"#, r#"{"protocolVersion":2,"protocolMinor":5}"#, r#"{"protocolVersion":2,"protocolMinor":6}"#, r#"{"protocolVersion":2,"protocolMinor":7}"#, r#"{"protocolVersion":2,"protocolMinor":8}"#, r#"{"protocolVersion":2,"protocolMinor":9}"#, r#"{"protocolVersion":2,"protocolMinor":10}"#, r#"{"protocolVersion":2,"protocolMinor":11}"#, r#"{"protocolVersion":2,"protocolMinor":12}"#, r#"{"protocolVersion":2,"protocolMinor":13}"#, r#"{"protocolVersion":2,"protocolMinor":14}"#, r#"{"protocolVersion":2,"protocolMinor":15}"#] {
            assert_eq!(protocol_standing(&manifest(raw), &slack(true)), Ok(()), "{raw}");
        }
    }

    #[test]
    fn a_newer_minor_is_refused_naming_the_package_and_the_range() {
        assert_eq!(
            protocol_standing(&manifest(r#"{"protocolVersion":2,"protocolMinor":16}"#), &slack(true)).unwrap_err(),
            format!(
                "external \"slack\" (@listen-fire/slack 0.13.1) speaks adapter protocol 2.16; this listen-fire ({LF}) speaks 2.0–2.15. Upgrade listen-fire to a release that speaks 2.16 (the protocol's Changes list names it), or use a @listen-fire/slack that speaks 2.15 or lower."
            )
        );
        assert_eq!(
            protocol_standing(&manifest(r#"{"protocolVersion":2,"protocolMinor":16}"#), &slack(false)).unwrap_err(),
            format!(
                "external \"slack\" speaks adapter protocol 2.16; this listen-fire ({LF}) speaks 2.0–2.15. Upgrade listen-fire to a release that speaks 2.16 (the protocol's Changes list names it), or use a version of it that speaks 2.15 or lower."
            )
        );
    }

    #[test]
    fn a_newer_major_is_refused() {
        assert_eq!(
            protocol_standing(&manifest(r#"{"protocolVersion":3}"#), &slack(false)).unwrap_err(),
            format!("external \"slack\": speaks adapter protocol 3; this listen-fire ({LF}) speaks 2.0–2.15. Upgrade listen-fire.")
        );
    }

    #[test]
    fn an_older_major_is_refused_in_the_words_it_always_was() {
        assert_eq!(
            protocol_standing(&manifest(r#"{"protocolVersion":1}"#), &slack(false)).unwrap_err(),
            "external \"slack\": protocolVersion: expected 2, got 1 — this adapter targets an older adapter protocol; update it to protocol version 2."
        );
        assert!(protocol_standing(&manifest("{}"), &slack(false)).unwrap_err().contains("got nothing"));
    }

    #[test]
    fn a_minor_that_is_not_a_whole_number_is_refused() {
        assert_eq!(
            protocol_standing(&manifest(r#"{"protocolVersion":2,"protocolMinor":1.5}"#), &slack(false)).unwrap_err(),
            "external \"slack\": protocolMinor: expected a whole number, got 1.5."
        );
    }

    #[test]
    fn a_slot_modules_refusal_names_its_slot() {
        let acme = Speaker { name: "acme_store", slot: Some("store"), package: None };
        assert!(
            protocol_standing(&manifest(r#"{"protocolVersion":2,"protocolMinor":16}"#), &acme)
                .unwrap_err()
                .starts_with(&format!("core module \"acme_store\" (store slot) speaks adapter protocol 2.16; this listen-fire ({LF}) speaks 2.0–2.15."))
        );
        assert_eq!(
            protocol_standing(&manifest(r#"{"protocolVersion":3}"#), &acme).unwrap_err(),
            format!("core module \"acme_store\" (store slot): speaks adapter protocol 3; this listen-fire ({LF}) speaks 2.0–2.15. Upgrade listen-fire.")
        );
        assert_eq!(
            protocol_standing(&manifest(r#"{"protocolVersion":1}"#), &acme).unwrap_err(),
            "core module \"acme_store\" (store slot): protocolVersion: expected 2, got 1 — this module targets an older adapter protocol; update it to protocol version 2."
        );
    }

    /// A listen-fire up to 0.12.9 speaks 2.0 to 2.3. A module that offers
    /// `refreshEventSubscription` (2.4), a `.watch` (2.1) or
    /// `work.enqueueIfAbsent` (2.2) states 0, so such a listen-fire still reads it,
    /// and simply never calls the method.
    #[test]
    fn an_older_lf_reads_a_module_offering_a_newer_method() {
        // Airtable's methods as a manifest lists them, stamped as the kits stamp it.
        let frame = |declarations: &str| {
            let Js::Obj(mut raw) = manifest(declarations) else { unreachable!() };
            raw.insert("protocolVersion".into(), Js::Num(2.into()));
            raw.insert("methods".into(), Js::strings(["ensureEventSubscription", "refreshEventSubscription", "movements.watch", "work.enqueueIfAbsent"]));
            let minor = module_wire::envelope::protocol_minor_of(&Js::Obj(raw.clone()));
            raw.insert("protocolMinor".into(), Js::Num(minor.into()));
            Js::Obj(raw)
        };
        let offered = frame("{}");
        assert_eq!(offered.get("protocolMinor").map(Js::to_json).as_deref(), Some("0"));
        assert_eq!(standing_within(&offered, &slack(false), 3), Ok(()));
        let declared = frame(r#"{"protocolMinor":3}"#);
        assert_eq!(declared.get("protocolMinor").map(Js::to_json).as_deref(), Some("3"), "an author's declared minor is stated");
        assert_eq!(standing_within(&declared, &slack(false), 3), Ok(()));
        assert!(standing_within(&frame(r#"{"protocolMinor":4}"#), &slack(false), 3).unwrap_err().contains("speaks adapter protocol 2.4; this listen-fire"));
    }

    #[test]
    fn a_method_a_slot_gained_is_named_with_its_minor() {
        assert_eq!(method_with_minor("movements.watch"), "movements.watch (adapter protocol 2.1)");
        assert_eq!(method_with_minor("work.enqueueIfAbsent"), "work.enqueueIfAbsent (adapter protocol 2.2)");
    }

    /// listen-fire speaks what the kit's wire knows, and both are the TypeScript's:
    /// `PROTOCOL_MINOR` and every row of `PROTOCOL_MINORS` in protocol.ts.
    #[test]
    fn the_minors_are_the_typescript_protocols() {
        use module_wire::envelope::{MinorUse, PROTOCOL_MINOR, PROTOCOL_MINORS};
        assert_eq!(SPEAKS_MINOR, PROTOCOL_MINOR);
        let protocol = include_str!("../../../packages/engine-contracts/protocol.ts");
        assert!(protocol.contains(&format!("export const PROTOCOL_MINOR = {SPEAKS_MINOR};")), "protocol.ts states another PROTOCOL_MINOR");
        let start = protocol.find("export const PROTOCOL_MINORS").expect("protocol.ts has PROTOCOL_MINORS");
        let end = start + protocol[start..].find("];").expect("the table ends");
        let rows: Vec<&str> = protocol[start..end].lines().map(str::trim).filter(|l| l.starts_with("{ minor: ")).collect();
        let ours: Vec<String> = PROTOCOL_MINORS
            .iter()
            .map(|e| {
                let uses = match e.uses {
                    MinorUse::Method(name) => format!("{{ method: '{name}' }}"),
                    MinorUse::MethodEndingWith(ending) => format!("{{ methodEndingWith: '{ending}' }}"),
                };
                format!("{{ minor: {}, feature: '{}', uses: {uses} }},", e.minor, e.feature)
            })
            .collect();
        assert_eq!(rows, ours);
    }

    fn answered(body: &str) -> Result<Js, RpcError> {
        let call = Call {
            base_url: "http://m",
            bearer: None,
            team_id: "t",
            method: "updateRecord",
            cache_scope_id: "c",
            params: serde_json::Value::Null,
            auth: None,
            kit_label: None,
        };
        read_answer(&call, body.as_bytes(), &mut Beside::default())
    }

    /// LIMITER-ATTACK-RECHECK.md, finding N2: a `retryAfter` that cannot be read was dropped, so the
    /// module's ask for a wait went unheard. Now it is the least wait; one that can be read is held to the bounds.
    #[test]
    fn a_module_answers_retry_after_is_read_as_every_named_wait_and_one_that_cannot_be_read_is_the_least() {
        let retry_after = |value: &str| {
            let mut beside = Beside::default();
            let call = Call { base_url: "http://m", bearer: None, team_id: "t", method: "updateRecord", cache_scope_id: "c", params: serde_json::Value::Null, auth: None, kit_label: None };
            read_answer(&call, format!(r#"{{"ok":true,"result":null,"retryAfter":{value}}}"#).as_bytes(), &mut beside).unwrap();
            beside.retry_after_ms
        };
        let read: Vec<Option<u64>> = ["0", "1.5", "1e15", "-1", "\"5\"", "{}", "null"].into_iter().map(retry_after).collect();
        assert_eq!(read, [Some(1_000), Some(1_500), Some(120_000), Some(1_000), Some(1_000), Some(1_000), None], "null names no wait, as an absent member does");
        let mut beside = Beside::default();
        read_answer(&Call { base_url: "http://m", bearer: None, team_id: "t", method: "m", cache_scope_id: "c", params: serde_json::Value::Null, auth: None, kit_label: None }, br#"{"ok":true,"result":null}"#, &mut beside).unwrap();
        assert_eq!(beside.retry_after_ms, None, "a module that names no wait asks for none");
    }

    #[test]
    fn a_refusal_on_the_wire_is_kept_whole_on_the_error() {
        let error = answered(r#"{"ok":false,"error":{"code":"write_not_applied","message":"Held for case C-7","retryable":false,"refusal":{"kind":"LegalHold","fields":{"caseId":"C-7"}}}}"#).unwrap_err();
        let RpcError::Protocol { refusal: Some(refusal), .. } = &error else { panic!("a protocol error with its refusal, got {error:?}") };
        assert_eq!(refusal.to_json(), r#"{"kind":"LegalHold","fields":{"caseId":"C-7"}}"#);
    }

    #[test]
    fn an_unhandled_refusal_names_its_kind_in_the_message() {
        let error = answered(r#"{"ok":false,"error":{"code":"write_not_applied","message":"Held for case C-7","retryable":false,"refusal":{"kind":"LegalHold","fields":{}}}}"#).unwrap_err();
        assert_eq!(error.message(), "Remote adapter error for method \"updateRecord\": write_not_applied (LegalHold) — Held for case C-7");
    }

    #[test]
    fn a_failure_without_a_refusal_reads_as_today() {
        let error = answered(r#"{"ok":false,"error":{"code":"write_not_applied","message":"Slow down","retryable":false}}"#).unwrap_err();
        assert_eq!(error.message(), "Remote adapter error for method \"updateRecord\": write_not_applied — Slow down");
        assert!(matches!(error, RpcError::Protocol { refusal: None, .. }));
    }

    #[test]
    fn each_failure_carries_the_typescript_errors_words() {
        let protocol = RpcError::Protocol { code: "internal".into(), message: "boom".into(), method: "describe".into(), refusal: None };
        assert_eq!(protocol.message(), "Remote adapter error for method \"describe\": internal — boom");
        assert_eq!(protocol.name(), "RemoteProtocolError");
        let transport = RpcError::Transport { status: 502, method: "getRelated".into() };
        assert_eq!(transport.message(), "Remote adapter transport error (HTTP 502) for method \"getRelated\"");
        assert_eq!(transport.status(), Some(502));
    }
}
