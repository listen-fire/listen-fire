//! The host's adapters for one segment: the instances `adapters.resolve`
//! hands the engine an id for, and each `adapters.call` dispatched into one —
//! a port of movement-engine's `engine/adapter_table.ts` over its remote
//! adapter (`adapters/remote/index.ts`), since every external listen-fire reaches
//! is a process speaking adapter protocol 2. The same rewriting the
//! TypeScript remote adapter does: a position's files in the wire's spelling,
//! a written file exposed at a URL the external fetches, a file read back
//! (only at a field the external's own catalog declares a file, or a
//! resource's `fileRef`) named as one this install owns. Every answer is held
//! to its protocol schema (module_wire::results), every request a call inside
//! a run makes counts against the run's limit (crate::run_requests), and a
//! rehearsed instance (`dryRun`) captures its writes instead of making them
//! (`engine/dry_run_adapter.ts`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use crate::documents::Documents;
use crate::credential_calls::{CallOrigin, Sending, Target, send};
use crate::externals::{Reach, RunningExternal};
use crate::file_ref::{Owner, descriptor_of, owned_file_source, owner_of, wire_position, wire_resource_record, wire_resource_shaped, wire_source};
use crate::json::{Js, Obj};
use crate::module_transport;
use crate::obj;
use crate::project::Project;
use crate::protocol::{RpcError, refusal_kind};
use crate::secrets::{Credential, Credentials, credential_for, signer_of};
use crate::wire::{Hv, json_of_js};
use module_wire::results as wire_results;

/// `ADAPTER_METHODS`, in order: what an instance can be asked.
pub const ADAPTER_METHODS: &[&str] = &[
    "listEntryPoints",
    "describe",
    "edgesFrom",
    "resolveEntity",
    "getFieldValue",
    "getRelated",
    "iterateRelatedPage",
    "preprocessInbound",
    "listEventTypes",
    "createRecord",
    "updateRecord",
    "deleteRecord",
    "linkRecords",
    "unlinkRecords",
    "ensureEventSubscription",
    "removeEventSubscription",
    "awaitKeys",
    "readRecord",
    "translateFilter",
    "getDedupRules",
    "describeOpaqueId",
    "invokeFieldFunction",
];

/// The adapter methods that change the external system: a dry run rehearses
/// the record writes instead of calling them, and a segment past its wall
/// clock still waits for any of these in flight rather than cut it off.
pub const WRITE_METHODS: &[&str] =
    &["createRecord", "updateRecord", "deleteRecord", "linkRecords", "unlinkRecords", "ensureEventSubscription", "removeEventSubscription"];

/// The record write a method makes, as a run's history names its action.
fn committed_action(method: &str) -> Option<&'static str> {
    match method {
        "createRecord" => Some("create"),
        "updateRecord" => Some("update"),
        "deleteRecord" => Some("delete"),
        "linkRecords" => Some("link"),
        "unlinkRecords" => Some("unlink"),
        _ => None,
    }
}

/// `OPTIONAL_REMOTE_METHODS`: a remote instance has one only when the
/// external advertises it.
pub(crate) const OPTIONAL_REMOTE_METHODS: &[&str] = &[
    "edgesFrom",
    "preprocessInbound",
    "listEventTypes",
    "readRecord",
    "describeOpaqueId",
    "translateFilter",
    "getDedupRules",
    "resolveFileRef",
    "invokeFieldFunction",
    "linkRecords",
    "unlinkRecords",
    "ensureEventSubscription",
    "removeEventSubscription",
    "awaitKeys",
];

struct FromOwner<'a> {
    file: &'a Obj,
    owner: &'a Instance,
    adapter_type: &'a str,
    handle: &'a str,
    /// The most bytes of the file the caller can take, when that is less than a file's own limit.
    room: Option<u64>,
}

/// A vendor file's bytes, and whether the host's store already held them when the owner answered.
enum Fetched {
    /// A copy the store holds: its length is known and its body is not read.
    Held { object_uri: String, size: u64, content_type: Option<String> },
    Bytes { bytes: Vec<u8>, content_type: Option<String> },
    /// The vendor's answer is longer than the room the caller gave: nothing past the room was read.
    PastTheRoom { declared: Option<u64> },
}

/// What a fire's storing gets for one file.
pub(crate) enum FireFetched {
    /// A file the host held already: its descriptor, as it is.
    Held(Obj),
    /// A file the host holds now, because a copy of it was found for this run or its module stored it: the descriptor of that copy.
    Copy(Obj),
    /// The bytes of a file that lived at a vendor, for the host to store.
    Bytes { name: String, bytes: Vec<u8>, content_type: Option<String>, came_from: crate::stored_files::VendorHandle },
}

/// Why a fire's fetch of one file came to nothing.
pub(crate) enum FireUnfetched {
    /// The reason, for a message that names the file.
    Why(String),
    /// More bytes than the fire has room for: the length the vendor declared, when it declared one.
    PastTheRoom { declared: Option<u64> },
}

impl From<String> for FireUnfetched {
    fn from(why: String) -> FireUnfetched {
        FireUnfetched::Why(why)
    }
}

/// `RESOURCES_REFERENCE_FIELD_ID`.
const RESOURCES_REFERENCE_FIELD_ID: &str = "_resources";

/// What the host's adapters reach: the project's started externals, the
/// credentials they are called under, and the document store files cross by.
pub struct Externals<'s> {
    pub project: &'s Project,
    pub running: &'s [std::rc::Rc<RunningExternal>],
    pub credentials: &'s Credentials,
    pub documents: &'s Documents,
    pub tenant: &'s str,
}

/// The name the engine's answer gives a vendor file the host could not take whole.
const VENDOR_FILE_REFUSED: &str = "VendorFileRefused";

/// A call's failure, as the engine is answered with it (`AdapterCallError`).
#[derive(Debug, Clone, PartialEq)]
pub enum CallFailure {
    /// The run made as many requests to outside systems as one may (crate::run_requests); `sent`: a request of
    /// the call went out before the limit stopped it, so a write it made may have been applied.
    RequestLimit { message: String, sent: bool },
    /// A vendor's file the host could not take whole (a status that is not a 2xx, a connection that failed
    /// or ended early, an answer too long or not finished in time): a failure of the read itself, where a
    /// module's own failure leaves the read to go on without the file.
    VendorFile(String),
    /// What the adapter (or the call to it) failed with: its message, its
    /// own name, the HTTP status it carries, and the module's error code
    /// (which says whether a failed write was applied), and the `refusal` it
    /// sent as the engine's error detail carries it (`refusal_detail`).
    /// `unanswered`: the call reached the module and ended without an answer the host read
    /// (`RpcError::Unanswered`, or an answer past `maxAnswerBytes` to a request that was sent).
    Adapter { message: String, name: Option<String>, status: Option<u16>, code: Option<String>, refusal: Option<Js>, unanswered: bool },
}

impl CallFailure {
    fn adapter(message: impl Into<String>) -> CallFailure {
        CallFailure::Adapter { message: message.into(), name: None, status: None, code: None, refusal: None, unanswered: false }
    }

    /// A write that failed while the files it holds were being fetched: nothing had been sent to the
    /// vendor, so it was not applied, whatever the fetch's own failure said.
    pub(crate) fn before_the_write_was_sent(self) -> CallFailure {
        let not_applied = Some(module_wire::envelope::WRITE_NOT_APPLIED_CODE.to_owned());
        match self {
            CallFailure::RequestLimit { message, .. } => CallFailure::RequestLimit { message, sent: false },
            CallFailure::VendorFile(message) => CallFailure::Adapter { message, name: Some(VENDOR_FILE_REFUSED.to_owned()), status: None, code: not_applied, refusal: None, unanswered: false },
            // The refusal belongs to the fetch's own call, not to the write.
            CallFailure::Adapter { message, name, status, .. } => CallFailure::Adapter { message, name, status, code: not_applied, refusal: None, unanswered: false },
        }
    }

    /// The read must fail, not go on without the file's contents.
    pub fn is_vendor_file_refused(&self) -> bool {
        matches!(self, CallFailure::VendorFile(_))
    }

    pub fn message(&self) -> &str {
        match self {
            CallFailure::RequestLimit { message, .. } | CallFailure::VendorFile(message) | CallFailure::Adapter { message, .. } => message,
        }
    }

    /// The module's error code, for a call the module itself answered failed.
    pub fn code(&self) -> Option<&str> {
        match self {
            CallFailure::RequestLimit { .. } | CallFailure::VendorFile(_) => None,
            CallFailure::Adapter { code, .. } => code.as_deref(),
        }
    }

    /// The module answered `budget_spent`: a model ask it made was refused past the run's budget.
    pub fn is_budget_spent(&self) -> bool {
        self.code() == Some(crate::protocol::BUDGET_SPENT_CODE)
    }

    /// The call reached the module and ended without its answer.
    pub fn unanswered(&self) -> bool {
        match self {
            CallFailure::RequestLimit { .. } | CallFailure::VendorFile(_) => false,
            CallFailure::Adapter { unanswered, .. } => *unanswered,
        }
    }

    /// The kind of the refusal the module sent with its failure, if it did.
    pub fn refusal_kind(&self) -> Option<&str> {
        match self {
            CallFailure::RequestLimit { .. } | CallFailure::VendorFile(_) => None,
            CallFailure::Adapter { refusal, .. } => refusal.as_ref()?.get("kind")?.as_str(),
        }
    }

    /// The error the TypeScript engine raises for it is named so.
    pub fn name(&self) -> Option<&str> {
        match self {
            CallFailure::RequestLimit { .. } => Some(crate::run_requests::RUN_REQUEST_LIMIT_NAME),
            CallFailure::VendorFile(_) => Some(VENDOR_FILE_REFUSED),
            CallFailure::Adapter { name, .. } => name.as_deref(),
        }
    }

    /// The answer's `error` (`AdapterCallError`).
    pub fn answer(&self) -> Js {
        match self {
            CallFailure::RequestLimit { message, .. } => Js::Obj(obj! { "kind" => Js::str("request_limit"), "message" => Js::str(message), "name" => Js::str(crate::run_requests::RUN_REQUEST_LIMIT_NAME) }),
            CallFailure::VendorFile(message) => Js::Obj(obj! { "kind" => Js::str("adapter_error"), "message" => Js::str(message), "name" => Js::str(VENDOR_FILE_REFUSED) }),
            CallFailure::Adapter { message, name, status, code, refusal, unanswered: _ } => {
                let mut out = obj! { "kind" => Js::str("adapter_error"), "message" => Js::str(message) };
                if let Some(name) = name {
                    out.insert("name".into(), Js::str(name));
                }
                let mut detail = Obj::new();
                if let Some(status) = status {
                    detail.insert("status".into(), Js::Num((*status).into()));
                }
                if let Some(code) = code {
                    detail.insert("code".into(), Js::str(code));
                }
                if let Some(refusal) = refusal {
                    detail.insert("refusal".into(), refusal.clone());
                }
                if !detail.is_empty() {
                    out.insert("detail".into(), Js::Obj(detail));
                }
                Js::Obj(out)
            }
        }
    }
}

impl From<RpcError> for CallFailure {
    fn from(error: RpcError) -> CallFailure {
        let (code, refusal) = match &error {
            RpcError::Protocol { code, message, refusal, .. } => (Some(code.clone()), refusal.as_ref().and_then(|r| refusal_detail(r, message))),
            RpcError::Unreachable(_) | RpcError::Unanswered(_) | RpcError::Transport { .. } | RpcError::Shape(_) | RpcError::AnswerTooLarge { .. } => (None, None),
        };
        let unanswered = matches!(error, RpcError::Unanswered(_) | RpcError::AnswerTooLarge { sent: true, .. });
        CallFailure::Adapter { message: error.message(), name: Some(error.name().to_string()), status: error.status(), code, refusal, unanswered }
    }
}

/// The module's refusal as the engine's error detail carries it, the one shape
/// every host hands on: `{ kind, message, fields }`, the kind non empty text,
/// the module's own sentence (the host's message wraps it in its own), `fields`
/// an object (`{}` when the module sent none, or not an object). A refusal that
/// is not an object, or whose kind is not non empty text, is none: the failure
/// is a plain write not applied. The TypeScript host writes the same rule
/// (engine-contracts `writeRefusalOf`), the embedding entry too (`AdapterReply::refused`).
fn refusal_detail(refusal: &Js, module_message: &str) -> Option<Js> {
    let kind = refusal_kind(refusal)?;
    let fields = match refusal.get("fields") {
        Some(fields @ Js::Obj(_)) => fields.clone(),
        _ => Js::Obj(Obj::new()),
    };
    Some(Js::Obj(obj! { "kind" => Js::str(kind), "message" => Js::str(module_message), "fields" => fields }))
}

/// One instance a segment resolved.
struct Instance {
    id: String,
    /// A run host unit's instance answers in-process (crate::units).
    unit: Option<crate::units::Unit>,
    running: usize,
    /// The credential it is called under, by its index in the credentials.
    credential: Option<usize>,
    /// Its id as the descriptors it owns name it (`config.credentialsId`).
    credentials_id: String,
    /// What it was resolved as: a file's owner is matched by it.
    resolved_type: String,
    resolved_credential: Option<String>,
    dry_run: bool,
    /// The construction's position args, carried on each call as `settings`.
    settings: Option<serde_json::Value>,
    cache_scope: String,
    /// The external's own catalog entries, by type, asked once each.
    described: RefCell<HashMap<String, Js>>,
}

/// The segment's adapters.
pub struct SegmentAdapters<'s> {
    segment_id: String,
    externals: &'s Externals<'s>,
    instances: RefCell<Vec<std::rc::Rc<Instance>>>,
    ids: RefCell<HashMap<String, String>>,
    /// Ids a rehearsal invented, so a parent naming one reads as rehearsed.
    minted: RefCell<HashSet<String>>,
    /// The writes a rehearsed instance captured (`CapturedWrite`), in order.
    pub captured: RefCell<Vec<Js>>,
    /// Every record write the system took, as a run's history lists a write
    /// (`{ adapter, recordType, recordId, action, committed }`): what a
    /// segment that then failed had already done.
    pub committed: RefCell<Vec<Js>>,
    /// Where each record created, updated or deleted is kept for the loop
    /// breaker (crate::loop_breaker); None for a walk, which writes nothing.
    pub ledger: Option<crate::loop_breaker::Ledger<'s>>,
    /// Where this segment's calls are made, which decides the module state
    /// each call is lent; chosen by whoever builds the segment, never assumed.
    origin: CallOrigin<'s>,
    /// When the reads of a stopped segment are dropped (its limit and the grace after it): the fetches a
    /// write makes of vendor files are reads, so they end then, while the write's own call, once sent, does not.
    reads_end_at: Cell<Option<tokio::time::Instant>>,
}

impl<'s> SegmentAdapters<'s> {
    pub fn reads_end_at(&self, at: tokio::time::Instant) {
        self.reads_end_at.set(Some(at));
    }

    /// `fetch`, dropped when the segment's reads are: the write that needed it is then not sent. The stop wins when both are ready at once.
    pub(crate) async fn read_until_the_segment_stops<T>(&self, fetch: impl std::future::Future<Output = Result<T, CallFailure>>) -> Result<T, CallFailure> {
        let Some(at) = self.reads_end_at.get() else { return fetch.await };
        tokio::select! {
            biased;
            () = tokio::time::sleep_until(at) => Err(CallFailure::adapter("the segment was stopped at its wall clock while the files this write holds were being fetched, so the write was not sent")),
            fetched = fetch => fetched,
        }
    }

    /// The project's externals, credentials and tenant this segment calls with.
    pub fn externals(&self) -> &'s Externals<'s> {
        self.externals
    }

    /// Where this segment's calls are made: inside its run, while an arrival
    /// is judged, or by a command.
    pub fn origin(&self) -> CallOrigin<'s> {
        self.origin
    }

    pub fn new(segment_id: &str, externals: &'s Externals<'s>, origin: CallOrigin<'s>) -> SegmentAdapters<'s> {
        SegmentAdapters {
            segment_id: segment_id.to_string(),
            externals,
            instances: RefCell::new(Vec::new()),
            ids: RefCell::new(HashMap::new()),
            minted: RefCell::new(HashSet::new()),
            captured: RefCell::new(Vec::new()),
            committed: RefCell::new(Vec::new()),
            ledger: None,
            origin,
            reads_end_at: Cell::new(None),
        }
    }

    /// `adapters.resolve`: the instance's id and what it is, as data.
    pub fn resolve(&self, adapter_type: &str, credentials_id: Option<&str>, construction_args: Option<&Obj>, dry_run: bool) -> Result<Js, String> {
        let mut args: Vec<(String, String)> = construction_args
            .map(|a| a.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string())).collect())
            .unwrap_or_default();
        args.sort();
        let position_settings = self.position_settings(adapter_type, &args);
        let key = serde_json::json!([adapter_type, credentials_id, args, dry_run]).to_string();
        let existing = self.ids.borrow().get(&key).cloned();
        let id = match existing {
            Some(id) => id,
            None => {
                let instance = self.construct(adapter_type, credentials_id, dry_run, position_settings)?;
                let id = instance.id.clone();
                self.instances.borrow_mut().push(std::rc::Rc::new(instance));
                self.ids.borrow_mut().insert(key, id.clone());
                id
            }
        };
        let instance = self.instance(&id).map_err(|f| f.message().to_string())?;
        Ok(self.describe_instance(&instance))
    }

    /// The arguments the module declares as position args (`positionArgs`), as the `settings` each call carries.
    fn position_settings(&self, adapter_type: &str, args: &[(String, String)]) -> Option<serde_json::Value> {
        let running = self.externals.running.iter().find(|r| r.external.manifest.name == adapter_type)?;
        let declared = running.position_args();
        let settings: serde_json::Map<String, serde_json::Value> =
            args.iter().filter(|(name, value)| !value.is_empty() && declared.iter().any(|d| d.name == *name)).map(|(name, value)| (name.clone(), serde_json::json!(value))).collect();
        (!settings.is_empty()).then_some(serde_json::Value::Object(settings))
    }

    fn construct(&self, adapter_type: &str, credentials_id: Option<&str>, dry_run: bool, settings: Option<serde_json::Value>) -> Result<Instance, String> {
        let ext = self.externals;
        let names = ext.running.iter().filter(|r| !r.is_plugin()).map(|r| r.external.manifest.name.as_str());
        if let Some(unit) = crate::units::unit_named(adapter_type, names) {
            let next = self.instances.borrow().len() + 1;
            return Ok(Instance {
                id: format!("{}:{next}", self.segment_id),
                unit: Some(unit),
                running: usize::MAX,
                credential: None,
                credentials_id: String::new(),
                resolved_type: unit.name().to_string(),
                resolved_credential: None,
                dry_run,
                settings: None,
                cache_scope: uuid::Uuid::new_v4().to_string(),
                described: RefCell::new(HashMap::new()),
            });
        }
        let Some(running) = ext.running.iter().position(|r| r.external.manifest.name == adapter_type) else {
            return Err(format!(
                "no external \"{adapter_type}\" in {} (install it as a folder there)",
                ext.project.externals_dir.display()
            ));
        };
        // A credential's id is its name in the secrets file.
        let credential = match credentials_id {
            Some(id) => Some(ext.credentials.iter().position(|c| c.name == id).ok_or_else(|| format!("no credential \"{id}\" in the secrets file"))?),
            None => credential_for(ext.credentials, adapter_type).and_then(|c| ext.credentials.iter().position(|o| std::ptr::eq(o, c))),
        };
        let credentials_id_of = credential.map(|i| ext.credentials[i].name.clone()).unwrap_or_default();
        let next = self.instances.borrow().len() + 1;
        Ok(Instance {
            id: format!("{}:{next}", self.segment_id),
            unit: None,
            running,
            credential,
            credentials_id: credentials_id_of,
            resolved_type: adapter_type.to_string(),
            resolved_credential: credentials_id.map(str::to_string),
            dry_run,
            settings,
            cache_scope: uuid::Uuid::new_v4().to_string(),
            described: RefCell::new(HashMap::new()),
        })
    }

    fn instance(&self, id: &str) -> Result<std::rc::Rc<Instance>, CallFailure> {
        self.instances.borrow().iter().find(|i| i.id == id).cloned().ok_or_else(|| {
            CallFailure::adapter(format!("no adapter instance '{id}' in segment '{}': it was never resolved there", self.segment_id))
        })
    }

    fn running(&self, instance: &Instance) -> &RunningExternal {
        &self.externals.running[instance.running]
    }

    /// The origin a component's call as `instance` is lent by its credential, as the call reads it.
    #[cfg(feature = "wasm")]
    fn lent_to(&self, instance: &Instance) -> Option<module_component::Origin> {
        let Reach::Component(module) = &self.running(instance).reach else { return None };
        let credential = self.externals.credentials.get(instance.credential?)?;
        crate::externals::lent_to_a_call(module.reaches().address_field.as_deref(), &crate::secret_stores::current_fields(credential))
    }

    fn advertises(&self, instance: &Instance, method: &str) -> bool {
        self.running(instance).methods.iter().any(|m| m == method)
    }

    /// Whether the remote instance has `method` (the factory's pruning).
    fn has(&self, instance: &Instance, method: &str) -> bool {
        match method {
            "iterateRelatedPage" | "iterateRelated" => self.advertises(instance, "iterateRelated") || self.advertises(instance, "iterateRelatedPage"),
            m if OPTIONAL_REMOTE_METHODS.contains(&m) => self.advertises(instance, m),
            _ => true,
        }
    }

    /// `describeInstance`.
    fn describe_instance(&self, instance: &Instance) -> Js {
        if let Some(unit) = instance.unit {
            return Js::Obj(obj! {
                "instance" => Js::str(&instance.id),
                "adapterType" => Js::str(unit.name()),
                "supportedTriggers" => Js::strings(["webhook"]),
                "capabilities" => Js::Obj(Obj::new()),
                "methods" => Js::strings(crate::units::METHODS),
                "walksContainers" => Js::Bool(false),
            });
        }
        let running = self.running(instance);
        let mut methods: Vec<&str> = ADAPTER_METHODS.iter().copied().filter(|m| self.has(instance, m)).collect();
        if self.has(instance, "iterateRelated") {
            methods.push("iterateRelated");
        }
        let mut out = obj! {
            "instance" => Js::str(&instance.id),
            "adapterType" => Js::str(&running.external.manifest.name),
            "supportedTriggers" => Js::strings(&running.supported_triggers),
            "capabilities" => running.runtime_capabilities.clone(),
            "methods" => Js::strings(methods),
            // A remote graph may have containers: assume it does.
            "walksContainers" => Js::Bool(true),
        };
        if let Some(id) = &running.webhook_event_type_id {
            out.insert("webhookEventTypeId".into(), Js::str(id));
        }
        Js::Obj(out)
    }

    /// One protocol call under the instance's credential, its answer held to the method's schema. Inside a run,
    /// the requests it makes are the run's (`credential_calls::send`).
    async fn rpc(&self, instance: &Instance, method: &str, params: Js) -> Result<Js, CallFailure> {
        let ext = self.externals;
        let running = self.running(instance);
        let credential: Option<&Credential> = instance.credential.map(|i| &ext.credentials[i]);
        let reached = running.reach.lease().await.map_err(CallFailure::adapter)?;
        let target = Target {
            external: &running.external,
            reached: &reached,
            declarations: &running.credential_declarations,
            methods: &running.methods,
            settings: &running.settings,
            limits: &running.limits,
            inbound_url: running.inbound_url.as_deref(),
            served_address_field: running.served_address_field.as_deref(),
        };
        let sending = Sending { tenant: ext.tenant, method, cache_scope_id: &instance.cache_scope, params: json_of_js(&params), settings: instance.settings.clone(), kit_label: crate::protocol::kit_call_label(method), origin: self.origin() };
        // The install's server secret signs a call made as a user credential.
        let signer = signer_of(ext.credentials, &running.external.manifest.name, credential);
        let raw = send(&target, ext.credentials, credential, signer, sending).await?;
        wire_results::check(method, &running.external.manifest.name, &raw)
            .map_err(|message| CallFailure::Adapter { message, name: Some("RemoteResponseShapeError".into()), status: None, code: None, refusal: None, unanswered: false })
    }

    /// `adapters.call`: the method's result as data, or its failure.
    pub async fn call(&self, instance_id: &str, method: &str, args: &Hv) -> Result<Option<Js>, CallFailure> {
        let instance = self.instance(instance_id)?;
        if let Some(unit) = instance.unit {
            return crate::units::call(unit, method, args).map(Some).map_err(CallFailure::adapter);
        }
        let adapter_type = self.running(&instance).external.manifest.name.clone();
        if !self.has(&instance, method) && !(method == "iterateRelatedPage") {
            return Err(CallFailure::adapter(format!("the '{adapter_type}' adapter does not implement {method}")));
        }
        if instance.dry_run
            && let Some(rehearsed) = self.rehearse(&instance, &adapter_type, method, args)
        {
            return rehearsed.map(Some);
        }
        let plain = args.js();
        let member = |key: &str| plain.get(key).cloned();
        let sent_at = crate::store::iso(0);
        let answer = match method {
            "listEntryPoints" | "listEventTypes" => self.rpc(&instance, method, Js::Obj(Obj::new())).await?,
            "describe" => self.describe(&instance, member("typeId").as_ref().and_then(Js::as_str).unwrap_or_default()).await?,
            "edgesFrom" => {
                let mut params = obj! { "position" => args.get("position").map(wire_position).unwrap_or(Js::Null) };
                if let Some(cursor) = member("cursor") {
                    params.insert("cursor".into(), cursor);
                }
                self.rpc(&instance, method, Js::Obj(params)).await?
            }
            "getFieldValue" => {
                let value = self.rpc(&instance, method, with_wire_position(&plain, args)).await?;
                self.owned_field_value(&instance, args, value).await?
            }
            "getRelated" => {
                let related = self.rpc(&instance, method, with_wire_position(&plain, args)).await?;
                if member("fieldId").as_ref().and_then(Js::as_str) == Some(RESOURCES_REFERENCE_FIELD_ID) {
                    owned_resources(&instance, &adapter_type, related)
                } else {
                    related
                }
            }
            "iterateRelatedPage" => self.related_page(&instance, &plain, args).await?,
            "createRecord" => {
                let input = self.to_wire_write_input_to(Some(&instance), &plain, args).await?;
                self.rpc(&instance, method, input).await?
            }
            "updateRecord" => {
                let input = self.to_wire_write_input_to(Some(&instance), &plain, args).await?;
                let result = self.rpc(&instance, method, input).await?;
                with_association(result, &plain)
            }
            "ensureEventSubscription" => match self.rpc(&instance, method, plain.clone()).await? {
                Js::Null => return Ok(None),
                registered => registered,
            },
            "removeEventSubscription" => {
                self.rpc(&instance, method, plain.clone()).await?;
                Js::Null
            }
            _ => self.rpc(&instance, method, plain.clone()).await?,
        };
        // Kept before anything yields; a store that cannot keep it fails the
        // call below, once the write is recorded as committed (it was sent).
        let mut kept = Ok(());
        if matches!(method, "createRecord" | "updateRecord" | "deleteRecord") {
            kept = self.note_sent(&adapter_type, &plain, &answer, &sent_at);
        }
        if let Some(action) = committed_action(method)
            && answer.get("notFound").is_none()
        {
            let record_id = answer.get("externalId").or_else(|| plain.get("externalId")).or_else(|| plain.get("recordId")).cloned().unwrap_or(Js::Null);
            self.committed.borrow_mut().push(Js::Obj(obj! {
                "adapter" => Js::str(&adapter_type),
                "recordType" => plain.get("recordType").cloned().unwrap_or(Js::Null),
                "recordId" => record_id,
                "action" => Js::str(action),
                "committed" => Js::Bool(true),
            }));
        }
        kept.map_err(CallFailure::adapter)?;
        Ok(Some(answer))
    }

    /// A record write the system took, kept in the write ledger
    /// (crate::loop_breaker) with when it was sent, before this segment
    /// yields to anything an echo of it could reach.
    fn note_sent(&self, adapter: &str, plain: &Js, answer: &Js, at: &str) -> Result<(), String> {
        let Some(ledger) = &self.ledger else { return Ok(()) };
        if answer.get("notFound").is_some() {
            return Ok(());
        }
        let record_type = plain.get("recordType").and_then(Js::as_str);
        let external_id = answer.get("externalId").or_else(|| plain.get("externalId")).and_then(Js::as_str);
        if let (Some(record_type), Some(external_id)) = (record_type, external_id) {
            return ledger.keep(crate::loop_breaker::LedgerRecord { adapter, record_type, external_id }, at);
        }
        Ok(())
    }

    /// `describe`, remembered per type for the instance (a failure is not).
    async fn describe(&self, instance: &Instance, type_id: &str) -> Result<Js, CallFailure> {
        if let Some(described) = instance.described.borrow().get(type_id) {
            return Ok(described.clone());
        }
        let described = self.rpc(instance, "describe", Js::Obj(obj! { "typeId" => Js::str(type_id) })).await?;
        instance.described.borrow_mut().insert(type_id.to_string(), described.clone());
        Ok(described)
    }

    /// `getFieldValue`'s answer, a file where the external's catalog declares
    /// the field a file.
    async fn owned_field_value(&self, instance: &Instance, args: &Hv, value: Js) -> Result<Js, CallFailure> {
        if !matches!(value, Js::Obj(_) | Js::Arr(_)) {
            return Ok(value);
        }
        let record_type = args.get("position").and_then(|p| p.get("recordType")).and_then(Hv::as_str);
        let field_id = args.get("fieldId").and_then(Hv::as_str).unwrap_or_default();
        let Some(record_type) = record_type else { return Ok(value) };
        let adapter_type = self.running(instance).external.manifest.name.clone();
        let described = self.describe(instance, record_type).await.map_err(|cause| {
            CallFailure::Adapter {
                message: format!(
                    "Remote adapter \"{adapter_type}\": describe({}) failed, so whether {} holds a file is not known — {}",
                    Js::str(record_type).to_json(),
                    Js::str(field_id).to_json(),
                    cause.message()
                ),
                name: Some("RemoteDescribeFailed".into()),
                status: None,
                code: None,
                refusal: None,
                unanswered: false,
            }
        })?;
        // The first field the catalog names so decides, as `find` does.
        let field = described.get("fields").and_then(Js::as_array).and_then(|fields| {
            fields.iter().find(|f| f.get("displayName").and_then(Js::as_str) == Some(field_id) || f.get("fieldId").and_then(Js::as_str) == Some(field_id))
        });
        if field.and_then(|f| f.get("kind")).and_then(Js::as_str) != Some("file") {
            return Ok(value);
        }
        Ok(match value {
            Js::Arr(items) => Js::Arr(items.iter().map(|m| owned_file(&adapter_type, &instance.credentials_id, m)).collect()),
            other => owned_file(&adapter_type, &instance.credentials_id, &other),
        })
    }

    /// One page of a traversal: the external's own page when it pages, else
    /// its whole `getRelated` as one page (`relatedPage`).
    async fn related_page(&self, instance: &Instance, plain: &Js, args: &Hv) -> Result<Js, CallFailure> {
        let mut input = match plain {
            Js::Obj(map) => map.clone(),
            _ => Obj::new(),
        };
        let cursor = input.shift_remove("cursor");
        if !self.has(instance, "iterateRelatedPage") {
            let mut params = input.clone();
            if let Some(position) = args.get("position") {
                params.insert("position".into(), wire_position(position));
            }
            let items = self.rpc(instance, "getRelated", Js::Obj(params)).await?;
            return Ok(Js::Obj(obj! { "items" => items }));
        }
        let method = if self.advertises(instance, "iterateRelatedPage") { "iterateRelatedPage" } else { "iterateRelated" };
        if let Some(position) = args.get("position") {
            input.insert("position".into(), wire_position(position));
        }
        input.insert("cursor".into(), cursor.unwrap_or(Js::Null));
        let page = self.rpc(instance, method, Js::Obj(input)).await?;
        let mut out = obj! { "items" => page.get("items").cloned().unwrap_or(Js::Arr(Vec::new())) };
        if let Some(next) = page.get("nextCursor").filter(|c| !matches!(c, Js::Null)) {
            out.insert("nextCursor".into(), next.clone());
        } else if matches!(page.get("more"), Some(Js::Bool(true))) {
            // Only a last page can say the module stopped at its own ceiling.
            out.insert("more".into(), Js::Bool(true));
        }
        Ok(Js::Obj(out))
    }

    /// `toWireWriteInput`: the parent set as a list, every file (in a field
    /// or a resource) exposed at a fetchable URL.
    ///
    /// To a module that reads stored files (`to`), a file that lives at a vendor is fetched and stored by the host
    /// first, as a `fire` stores its files, and goes as a stored file: no link on the host's listener.
    async fn to_wire_write_input_to(&self, to: Option<&Instance>, plain: &Js, args: &Hv) -> Result<Js, CallFailure> {
        self.exposed_write_input(to, plain, args).await.map_err(CallFailure::before_the_write_was_sent)
    }

    /// `to_wire_write_input_to` a module that is handed links, as one served by Node is.
    #[cfg(test)]
    pub(crate) async fn to_wire_write_input(&self, plain: &Js, args: &Hv) -> Result<Js, CallFailure> {
        self.to_wire_write_input_to(None, plain, args).await
    }

    async fn exposed_write_input(&self, to: Option<&Instance>, plain: &Js, args: &Hv) -> Result<Js, CallFailure> {
        let mut wired = self.wired_files_of_write(to, args).await?.into_iter();
        let mut out = match plain {
            Js::Obj(map) => map.clone(),
            _ => Obj::new(),
        };
        if let Some(Hv::Obj(fields)) = args.get("fields") {
            let mut exposed = Obj::new();
            for (name, value) in fields {
                exposed.insert(name.clone(), rebuild_with_files(value, &mut wired));
            }
            out.insert("fields".into(), Js::Obj(exposed));
        }
        let links = match args.get("parentLinks") {
            Some(Hv::List(links)) => Js::Arr(
                links
                    .iter()
                    .map(|link| {
                        let mut written = match link.js() {
                            Js::Obj(map) => map,
                            _ => Obj::new(),
                        };
                        if let Some(data) = link.get("data") {
                            written.insert("data".into(), wire_resource_record(data));
                        }
                        Js::Obj(written)
                    })
                    .collect(),
            ),
            _ => Js::Arr(Vec::new()),
        };
        out.insert("parentLinks".into(), links);
        if let Some(Hv::List(resources)) = args.get("resources") {
            let mut written = Vec::new();
            for resource in resources {
                let exposed = rebuild_with_files(resource, &mut wired);
                written.push(wire_resource_shaped(&Hv::of_js(&exposed)));
            }
            out.insert("resources".into(), Js::Arr(written));
        }
        Ok(Js::Obj(out))
    }

    /// `exposeWriteFileRefs`: every file in a written value (the fields, then the resources, in the order the
    /// write is rebuilt in) as the wire's spelling: its bytes at a URL, or, for a module that reads stored
    /// files, a stored file.
    async fn wired_files_of_write(&self, to: Option<&Instance>, args: &Hv) -> Result<Vec<Js>, CallFailure> {
        let mut files = Vec::new();
        if let Some(Hv::Obj(fields)) = args.get("fields") {
            for (_, value) in fields {
                collect_files(value, &mut files);
            }
        }
        if let Some(Hv::List(resources)) = args.get("resources") {
            for resource in resources {
                collect_files(resource, &mut files);
            }
        }
        match to.filter(|to| self.reads_stored_files(to)) {
            Some(_) => self.stored_for_write(&files).await,
            None => {
                let mut wired = Vec::with_capacity(files.len());
                for descriptor in files {
                    wired.push(self.file_to_wire(&descriptor).await?);
                }
                Ok(wired)
            }
        }
    }

    /// Whether the write goes to a module the host lends files: a component that declares them, called inside a run.
    fn reads_stored_files(&self, to: &Instance) -> bool {
        #[cfg(feature = "wasm")]
        if let (Reach::Component(module), CallOrigin::Run(_)) = (&self.running(to).reach, self.origin()) {
            return module.keeps_files();
        }
        let _ = to;
        false
    }

    /// `files` as a module that reads stored files is sent them. A file that lives at a vendor is stored first,
    /// by the route a `fire` uses, within the limits of one call. A write runs under its segment's lease, as the
    /// write itself is sent with no check of it, so no check is made before each file; the fetches end with the
    /// segment's reads, and count against the run's calls to modules as the fetch of a write's file always did.
    async fn stored_for_write(&self, files: &[Obj]) -> Result<Vec<Js>, CallFailure> {
        let CallOrigin::Run(in_run) = self.origin() else { return Err(CallFailure::adapter("a write stores its files inside a run")) };
        let to_store: Vec<Obj> = files.iter().filter(|file| is_stored_for_a_write(file)).cloned().collect();
        let stopped = || self.reads_end_at.get().is_some_and(|at| tokio::time::Instant::now() >= at);
        let storing = crate::fire_files::Storing { limits: crate::fire_files::Limits::default(), still_held: &|| true, stopped: &stopped };
        let into = crate::fire_files::StoreIn { documents: in_run.documents, run: in_run.id, tenant: self.externals.tenant };
        let stored = self.read_until_the_segment_stops(async {
            crate::fire_files::store_each(&ForAWrite(self), into, &to_store, storing, crate::fire_files::Passing::Write).await.map_err(|stop| match stop {
                crate::fire_files::Stop::Failed(message) => CallFailure::VendorFile(message),
                crate::fire_files::Stop::LeaseLost => CallFailure::adapter("the segment's lease was lost while the files this write holds were being stored, so the write was not sent"),
                crate::fire_files::Stop::SegmentStopped => CallFailure::adapter("the segment was stopped at its wall clock while the files this write holds were being fetched, so the write was not sent"),
            })
        })
        .await?;
        let mut stored = stored.into_iter();
        let mut wired = Vec::with_capacity(files.len());
        for file in files {
            wired.push(match is_stored_for_a_write(file) {
                true => stored_to_wire(file, stored.next().as_ref()),
                false => self.file_to_wire(file).await?,
            });
        }
        Ok(wired)
    }

    /// `fileRefToWire`: the descriptor's metadata, its owner in the wire's
    /// spelling, and a fetchable `url`.
    async fn file_to_wire(&self, file: &Obj) -> Result<Js, CallFailure> {
        let mut out = obj! { "__brand" => Js::str("FileRef") };
        for key in ["name", "contentType", "size"] {
            if let Some(v) = file.get(key) {
                out.insert(key.into(), v.clone());
            }
        }
        if let Some(source) = wire_source(file.get("source")) {
            out.insert("source".into(), source);
        }
        if let Some(url @ Js::Str(_)) = file.get("url") {
            out.insert("url".into(), url.clone());
        } else if file.get("source").is_some() {
            let (bytes, content_type) = self.read_until_the_segment_stops(self.redeem(file)).await?;
            let name = file.get("name").and_then(Js::as_str).unwrap_or("file");
            let expose = crate::documents::Expose { tenant: self.externals.tenant, name, content_type: content_type.as_deref(), bytes: &bytes };
            let url = self.externals.documents.expose(expose).await.map_err(CallFailure::adapter)?;
            out.insert("url".into(), Js::Str(url));
            if !out.contains_key("contentType")
                && let Some(content_type) = content_type
            {
                out.insert("contentType".into(), Js::Str(content_type));
            }
        }
        Ok(Js::Obj(out))
    }

    /// A file in a fire's arguments, as the fired run is to be handed it: the descriptor of a file the host
    /// holds, or the bytes of one that still lives at a vendor, fetched through its module's `resolveFileRef`.
    /// Its requests (the owner's `resolveFileRef`, and the host's own read of a link it answered) are the firing run's.
    /// An error is the reason, for a message that names the file.
    pub(crate) async fn fetch_for_fire(&self, file: &Obj, room: u64) -> Result<FireFetched, FireUnfetched> {
        let name = file.get("name").and_then(Js::as_str).unwrap_or("file").to_string();
        match owner_of(file.get("source")) {
            Some(Owner::Document { .. }) => Ok(FireFetched::Held(file.clone())),
            Some(Owner::Adapter { adapter_type, credential_id, handle }) => {
                let owners = self.owners_of(&adapter_type, credential_id.as_deref());
                let owner = match owners.as_slice() {
                    [] => return Err(format!("its module \"{adapter_type}\" is not connected here").into()),
                    [owner] => owner,
                    _ => return Err(format!("more than one connection of its module \"{adapter_type}\" is connected here, so none owns it").into()),
                };
                let from = FromOwner { file, owner, adapter_type: &adapter_type, handle: &handle, room: Some(room) };
                let fetched = self.fetch_from_owner(from).await.map_err(|e| e.message().to_string())?;
                Ok(match fetched {
                    Fetched::PastTheRoom { declared } => return Err(FireUnfetched::PastTheRoom { declared }),
                    Fetched::Held { object_uri, size, content_type } => {
                        let mut held = obj! {
                            "__brand" => Js::str("FileRef"),
                            "name" => Js::Str(name),
                            "size" => Js::Num(size.into()),
                            "source" => Js::Obj(obj! { "store" => Js::str("document"), "objectUri" => Js::Str(object_uri) }),
                        };
                        if let Some(content_type) = content_type.or_else(|| file.get("contentType").and_then(Js::as_str).map(str::to_string)) {
                            held.insert("contentType".into(), Js::Str(content_type));
                        }
                        FireFetched::Copy(held)
                    }
                    Fetched::Bytes { bytes, content_type } => FireFetched::Bytes { name, bytes, content_type, came_from: self.came_from(owner, &handle) },
                })
            }
            None => Err("it has no owner to fetch it from".to_string().into()),
        }
    }

    /// Which vendor file a stored copy is of, for the store's record of where a copy came from.
    fn came_from(&self, owner: &Instance, handle: &str) -> crate::stored_files::VendorHandle {
        let manifest = &self.running(owner).external.manifest;
        crate::stored_files::VendorHandle {
            owner: manifest.module_name().unwrap_or(&manifest.name).to_owned(),
            credential: Some(owner.credentials_id.clone()).filter(|id| !id.is_empty()),
            handle: handle.to_owned(),
        }
    }

    /// `redeemFileRef`: a file's bytes from its owner — the document store,
    /// or the external that owns it, through its `resolveFileRef`. A write
    /// redeems a file to expose it; a read (`files.resolveFileText`) to read it.
    pub async fn redeem(&self, file: &Obj) -> Result<(Vec<u8>, Option<String>), CallFailure> {
        let ext = self.externals;
        match owner_of(file.get("source")) {
            Some(Owner::Document { object_uri }) => {
                let name = file.get("name").and_then(Js::as_str).unwrap_or(&object_uri);
                let reading = format!("while reading the file \"{name}\"");
                let chunks = ext.documents.open_stream(ext.tenant, &object_uri).map_err(|e| CallFailure::adapter(e.for_the_run(&reading)))?;
                let bytes = crate::documents::collect(chunks, name, crate::documents::MAX_FILE_BYTES).await.map_err(|e| CallFailure::adapter(e.for_the_run(&reading)))?;
                Ok((bytes, file.get("contentType").and_then(Js::as_str).map(str::to_string)))
            }
            Some(Owner::Adapter { adapter_type, credential_id, handle }) => {
                let owners = self.owners_of(&adapter_type, credential_id.as_deref());
                let [owner] = owners.as_slice() else {
                    return Err(CallFailure::adapter(format!("no one instance of '{adapter_type}' in this segment owns the file {handle}")));
                };
                match self.fetch_from_owner(FromOwner { file, owner, adapter_type: &adapter_type, handle: &handle, room: None }).await? {
                    Fetched::Held { object_uri, content_type, .. } => {
                        let CallOrigin::Run(in_run) = self.origin() else { return Err(CallFailure::adapter("a stored copy is read inside a run")) };
                        Ok((read_stored(in_run.documents, ext.tenant, &object_uri).await?, content_type))
                    }
                    Fetched::Bytes { bytes, content_type } => Ok((bytes, content_type)),
                    Fetched::PastTheRoom { .. } => Err(CallFailure::adapter("a read with no room set was cut short")),
                }
            }
            None => Err(CallFailure::adapter("a file with no owner has no bytes to send")),
        }
    }

    /// The instances in this segment that could own a file of `adapter_type` (and `credential_id`, when the file names one).
    fn owners_of(&self, adapter_type: &str, credential_id: Option<&str>) -> Vec<std::rc::Rc<Instance>> {
        self.instances
            .borrow()
            .iter()
            .filter(|i| i.resolved_type == adapter_type || (i.unit.is_none() && self.running(i).external.manifest.name == adapter_type))
            .filter(|i| credential_id.is_none() || i.resolved_credential.as_deref() == credential_id || Some(i.credentials_id.as_str()) == credential_id)
            .cloned()
            .collect()
    }

    /// A vendor file's bytes from the instance that owns it: a copy this run already holds, the file the
    /// owner's own put stored, or the bytes at the url the owner answered.
    async fn fetch_from_owner(&self, from: FromOwner<'_>) -> Result<Fetched, CallFailure> {
        let FromOwner { file, owner, adapter_type, handle, room } = from;
        let ext = self.externals;
        if !self.has(owner, "resolveFileRef") {
            return Err(CallFailure::adapter(format!("the '{adapter_type}' adapter does not implement resolveFileRef")));
        }
        let came_from = self.came_from(owner, handle);
        // A file the owner already put in this run's store is read from there: the owner
        // is asked once a run, and another run asks again.
        if let CallOrigin::Run(in_run) = self.origin()
            && let Some(object_uri) = in_run.documents.find_from(ext.tenant, &came_from.finding(in_run.id)).map_err(|e| CallFailure::adapter(e.for_the_run("while finding a stored copy of a file")))?
            && let Some(size) = in_run.documents.found_copy_size(ext.tenant, &object_uri).map_err(|e| CallFailure::adapter(e.for_the_run(&format!("while reading the file {object_uri}"))))?
        {
            let size = within_one_file(size, &object_uri)?;
            return Ok(Fetched::Held { object_uri, size, content_type: file.get("contentType").and_then(Js::as_str).map(str::to_string) });
        }
        let mut reference = file.clone();
        let source = reference.shift_remove("source");
        if let Some(on_wire) = wire_source(source.as_ref()) {
            reference.insert("source".into(), on_wire);
        }
        let asked = Js::Obj(obj! { "ref" => Js::Obj(reference) });
        let resolved = self.rpc(owner, "resolveFileRef", asked).await?;
        // Outside a run a `stored` answer never gets here: the call's own record is empty, so the
        // answer is refused as a file the call did not store before the host reads it.
        if let (Some(stored), CallOrigin::Run(in_run)) = (resolved.get("stored"), self.origin()) {
            let Some(Owner::Document { object_uri }) = owner_of(stored.get("source")) else {
                return Err(CallFailure::adapter(format!("the file module \"{adapter_type}\" answered a stored file that is not one of this host's")));
            };
            let size = stored_size(in_run.documents, ext.tenant, &object_uri)?;
            in_run.documents.note_from(ext.tenant, &object_uri, &came_from).map_err(|e| CallFailure::adapter(e.for_the_run("while recording a stored copy of a file")))?;
            let content_type = resolved.get("contentType").or_else(|| stored.get("contentType")).and_then(Js::as_str).map(str::to_string);
            return Ok(Fetched::Held { object_uri, size, content_type });
        }
        let url = resolved.get("url").and_then(Js::as_str).unwrap_or_default().to_string();
        let bound = room.map_or(crate::documents::MAX_FILE_BYTES, |room| room.min(crate::documents::MAX_FILE_BYTES));
        let name = file.get("name").and_then(Js::as_str).unwrap_or(handle);
        let within = crate::module_hosts::call_timeout();
        let counted = self.counted_read(owner)?;
        let run = self.origin().run_requests();
        let package = self.came_from(owner, handle).owner;
        if let Some(run) = run {
            run.room_for(&package).map_err(|message| CallFailure::RequestLimit { message, sent: false })?;
        }
        #[cfg(feature = "wasm")]
        let lent = self.lent_to(owner);
        let reading = Reading {
            url: &url,
            limits: module_transport::Limits { bytes: bound, within },
            counted: counted.as_ref(),
            run: run.map(|run| &**run),
            #[cfg(feature = "wasm")]
            lent: lent.as_ref(),
        };
        let (bytes, fetched_type) = match fetch_owned_file(&self.running(owner).reach, adapter_type, reading).await {
            Ok(fetched) => fetched,
            Err(module_transport::Failure::OverTheBound { declared }) => {
                return match room {
                    Some(room) if room < crate::documents::MAX_FILE_BYTES => Ok(Fetched::PastTheRoom { declared }),
                    _ => Err(CallFailure::VendorFile(crate::documents::over_the_limit(name).message().to_string())),
                };
            }
            Err(module_transport::Failure::TimedOut) => {
                let why = format!("the vendor did not finish answering with the file \"{name}\" within {}", crate::module_hosts::seconds(within));
                return Err(CallFailure::VendorFile(why));
            }
            Err(module_transport::Failure::Status(status)) => return Err(CallFailure::VendorFile(format!("the vendor answered {status} for the file \"{name}\""))),
            Err(module_transport::Failure::Unreached(why)) => return Err(CallFailure::VendorFile(format!("the vendor could not be reached for the file \"{name}\": {why}"))),
            Err(module_transport::Failure::Cut { declared, arrived }) => {
                let of = declared.map_or(String::new(), |declared| format!(" of {declared}"));
                return Err(CallFailure::VendorFile(format!("the vendor closed the connection before the whole file \"{name}\" arrived ({arrived}{of} bytes)")));
            }
            Err(module_transport::Failure::Garbled(_)) => return Err(CallFailure::VendorFile(format!("the vendor's answer with the file \"{name}\" was not HTTP"))),
            Err(module_transport::Failure::NoPlace(why)) => return Err(CallFailure::VendorFile(format!("listen-fire did not read the file \"{name}\": {why}"))),
            Err(module_transport::Failure::Other(message)) => return Err(CallFailure::VendorFile(message)),
        };
        let content_type = resolved.get("contentType").and_then(Js::as_str).map(str::to_string).or(fetched_type);
        Ok(Fetched::Bytes { bytes, content_type })
    }

    /// How the host's own read of a link `owner` answered is counted: at the module's declared limits, under
    /// the credential entry the module's own call was made as, when the module counts each request (`hostLimits`).
    fn counted_read(&self, owner: &Instance) -> Result<Option<CountedRead>, CallFailure> {
        let running = self.running(owner);
        if !running.limits.per_request {
            return Ok(None);
        }
        let ext = self.externals;
        let module = running.external.manifest.name.as_str();
        let credential = owner.credential.map(|i| ext.credentials[i].name.as_str());
        let caller = crate::credential_calls::caller_of(crate::credential_calls::CallerOf { module, credentials: ext.credentials, credential, team: ext.tenant });
        let opening = crate::request_gate::Opening { module, credential: caller.credential.or(caller.install), request: caller.request(&running.limits.declared), limiter: crate::limiter::slot() };
        let (asking, ticket) = crate::request_gate::Asking::open(opening).map_err(|why| CallFailure::adapter(format!("the limiter refused a read for \"{module}\": {why}")))?;
        Ok(Some(CountedRead { asking, _ticket: ticket }))
    }

    /// A rehearsed instance's write: captured, never made. None for a call
    /// a rehearsal passes through to the live instance.
    fn rehearse(&self, instance: &Instance, adapter_type: &str, method: &str, args: &Hv) -> Option<Result<Js, CallFailure>> {
        let plain = args.js();
        let text = |key: &str| plain.get(key).cloned().unwrap_or(Js::Null);
        let parents = || -> Option<Js> {
            let links = plain.get("parentLinks").and_then(Js::as_array).filter(|l| !l.is_empty())?;
            Some(Js::Arr(
                links
                    .iter()
                    .map(|link| {
                        let id = link.get("externalId").cloned().unwrap_or(Js::Null);
                        let mut out = obj! {
                            "edgeName" => link.get("edgeName").cloned().unwrap_or(Js::Null),
                            "recordType" => link.get("recordType").cloned().unwrap_or(Js::Null),
                            "externalId" => id.clone(),
                        };
                        if id.as_str().is_some_and(|id| self.minted.borrow().contains(id)) {
                            out.insert("rehearsed".into(), Js::Bool(true));
                        }
                        Js::Obj(out)
                    })
                    .collect(),
            ))
        };
        let capture = |mut write: Obj, parents: Option<Js>| {
            if let Some(parents) = parents {
                write.insert("parents".into(), parents);
            }
            self.captured.borrow_mut().push(Js::Obj(write));
        };
        let link_of = |plain: &Js| {
            let from = plain.get("from");
            let to = plain.get("to");
            obj! {
                "adapterType" => Js::str(adapter_type),
                "recordType" => from.and_then(|f| f.get("recordType")).cloned().unwrap_or(Js::Null),
                "externalId" => from.and_then(|f| f.get("externalId")).cloned().unwrap_or(Js::Null),
                "link" => Js::Obj(obj! {
                    "edgeName" => plain.get("edgeName").cloned().unwrap_or(Js::Null),
                    "toRecordType" => to.and_then(|t| t.get("recordType")).cloned().unwrap_or(Js::Null),
                    "toExternalId" => to.and_then(|t| t.get("externalId")).cloned().unwrap_or(Js::Null),
                }),
            }
        };
        Some(Ok(match method {
            "createRecord" => {
                let external_id = uuid::Uuid::new_v4().to_string();
                let parents = parents();
                self.minted.borrow_mut().insert(external_id.clone());
                capture(
                    obj! { "kind" => Js::str("create"), "adapterType" => Js::str(adapter_type), "recordType" => text("recordType"), "fields" => text("fields") },
                    parents,
                );
                Js::Obj(obj! { "adapterType" => Js::str(adapter_type), "externalId" => Js::Str(external_id), "data" => Js::Obj(Obj::new()) })
            }
            "updateRecord" => {
                let parents = parents();
                let association = if parents.is_none() { "none" } else { "made" };
                capture(
                    obj! {
                        "kind" => Js::str("update"),
                        "adapterType" => Js::str(adapter_type),
                        "recordType" => text("recordType"),
                        "fields" => text("fields"),
                        "externalId" => text("externalId"),
                    },
                    parents,
                );
                Js::Obj(obj! {
                    "adapterType" => Js::str(adapter_type),
                    "externalId" => text("externalId"),
                    "data" => Js::Obj(Obj::new()),
                    "association" => Js::str(association),
                })
            }
            "deleteRecord" => {
                capture(
                    obj! { "kind" => Js::str("delete"), "adapterType" => Js::str(adapter_type), "recordType" => text("recordType"), "externalId" => text("externalId") },
                    None,
                );
                Js::Obj(Obj::new())
            }
            "linkRecords" | "unlinkRecords" if self.advertises(instance, method) => {
                let mut write = obj! { "kind" => Js::str(if method == "linkRecords" { "link" } else { "unlink" }) };
                write.extend(link_of(&plain));
                capture(write, None);
                if method == "linkRecords" { Js::Obj(obj! { "created" => Js::Bool(true) }) } else { Js::Obj(obj! { "removed" => Js::Bool(true) }) }
            }
            _ => return None,
        }))
    }
}

/// `{...input, position: wirePosition(input.position)}`.
fn with_wire_position(plain: &Js, args: &Hv) -> Js {
    let mut out = match plain {
        Js::Obj(map) => map.clone(),
        other => return other.clone(),
    };
    if let Some(position) = args.get("position") {
        out.insert("position".into(), wire_position(position));
    }
    Js::Obj(out)
}

/// An update's answer: an external that says nothing of the parent it was
/// handed has told nothing, which reads as `unsupported`.
fn with_association(result: Js, input: &Js) -> Js {
    let Js::Obj(mut map) = result else { return result };
    if map.contains_key("notFound") || map.contains_key("association") {
        return Js::Obj(map);
    }
    let linked = input.get("parentLinks").and_then(Js::as_array).is_some_and(|l| !l.is_empty());
    map.insert("association".into(), Js::str(if linked { "unsupported" } else { "none" }));
    Js::Obj(map)
}

/// `ownedFile`: a file read off the wire named as one this install owns.
fn owned_file(adapter_type: &str, credentials_id: &str, value: &Js) -> Js {
    let Some(mut descriptor) = descriptor_of(value) else { return value.clone() };
    let source = descriptor.shift_remove("source");
    let handle = source
        .as_ref()
        .and_then(|s| s.get("handle"))
        .and_then(Js::as_str)
        .map(str::to_string)
        .or_else(|| descriptor.get("url").and_then(Js::as_str).map(str::to_string));
    if let Some(handle) = handle {
        descriptor.insert("source".into(), owned_file_source(adapter_type, credentials_id, &handle));
    }
    Js::Obj(descriptor)
}

/// `ownedResource` over a `_resources` reference's records.
fn owned_resources(instance: &Instance, adapter_type: &str, related: Js) -> Js {
    let Js::Arr(items) = related else { return related };
    Js::Arr(
        items
            .into_iter()
            .map(|mut item| {
                if let Js::Obj(item_map) = &mut item
                    && let Some(Js::Obj(position)) = item_map.get_mut("position")
                    && let Some(Js::Obj(identity)) = position.get_mut("identity")
                    && let Some(Js::Obj(data)) = identity.get_mut("data")
                    && let Some(slot) = data.get("fileRef").filter(|s| !matches!(s, Js::Null)).cloned()
                {
                    data.insert("fileRef".into(), owned_file(adapter_type, &instance.credentials_id, &slot));
                }
                item
            })
            .collect(),
    )
}

/// A file a write sends that names an owner, which a module that reads stored files is handed as a stored file whether or not it
/// also carries a link: only a file with no owner (made from a web address) goes as its link.
fn is_stored_for_a_write(file: &Obj) -> bool {
    file.get("source").is_some()
}

/// A stored file as the wire carries it: the descriptor's metadata and the store as its owner, with no link.
fn stored_to_wire(file: &Obj, stored: Option<&Obj>) -> Js {
    let held = stored.unwrap_or(file);
    let mut out = obj! { "__brand" => Js::str("FileRef") };
    for key in ["name", "contentType", "size"] {
        if let Some(v) = held.get(key).or_else(|| file.get(key)) {
            out.insert(key.into(), v.clone());
        }
    }
    if let Some(source) = wire_source(held.get("source")) {
        out.insert("source".into(), source);
    }
    Js::Obj(out)
}

/// Fetches a write's files for the store: its requests are the run's, as a fire's are.
struct ForAWrite<'a, 's>(&'a SegmentAdapters<'s>);

impl crate::fire_files::FetchesForFire for ForAWrite<'_, '_> {
    async fn fetch_for_fire(&self, file: &Obj, room: u64) -> Result<FireFetched, FireUnfetched> {
        self.0.fetch_for_fire(file, room).await
    }
}

fn collect_files(value: &Hv, out: &mut Vec<Obj>) {
    match value {
        Hv::File { descriptor, .. } => out.push(descriptor.clone()),
        Hv::List(items) => items.iter().for_each(|i| collect_files(i, out)),
        Hv::Obj(entries) => entries.iter().for_each(|(_, v)| collect_files(v, out)),
        _ => {}
    }
}

fn rebuild_with_files(value: &Hv, wired: &mut impl Iterator<Item = Js>) -> Js {
    match value {
        Hv::File { .. } => wired.next().unwrap_or(Js::Null),
        Hv::List(items) => Js::Arr(items.iter().map(|i| rebuild_with_files(i, wired)).collect()),
        Hv::Obj(entries) => {
            let mut map = Obj::new();
            for (k, v) in entries {
                map.insert(k.clone(), rebuild_with_files(v, wired));
            }
            Js::Obj(map)
        }
        other => other.js(),
    }
}

/// The length of a stored copy, asked of the store with no body read, within one file's limit.
fn stored_size(documents: &crate::documents::Documents, tenant: &str, object_uri: &str) -> Result<u64, CallFailure> {
    let size = documents.size_of(tenant, object_uri).map_err(|e| CallFailure::adapter(e.for_the_run(&format!("while reading the file {object_uri}"))))?;
    within_one_file(size, object_uri)
}

fn within_one_file(size: u64, object_uri: &str) -> Result<u64, CallFailure> {
    match size > crate::documents::MAX_FILE_BYTES {
        true => Err(CallFailure::adapter(crate::documents::over_the_limit(object_uri).message())),
        false => Ok(size),
    }
}

async fn read_stored(documents: &crate::documents::Documents, tenant: &str, object_uri: &str) -> Result<Vec<u8>, CallFailure> {
    let reading = format!("while reading the file {object_uri}");
    let chunks = documents.open_stream(tenant, object_uri).map_err(|e| CallFailure::adapter(e.for_the_run(&reading)))?;
    crate::documents::collect(chunks, object_uri, crate::documents::MAX_FILE_BYTES).await.map_err(|e| CallFailure::adapter(e.for_the_run(&reading)))
}

/// The bytes of a file its owner answered at `url`, and their content type.
/// A component's URL is fetched only as the component itself could have
/// fetched it: a URL is no way around the hosts it may reach.
#[cfg_attr(not(feature = "wasm"), allow(unused_variables))]
async fn fetch_owned_file(reach: &Reach, adapter_type: &str, reading: Reading<'_>) -> Result<(Vec<u8>, Option<String>), module_transport::Failure> {
    #[cfg(feature = "wasm")]
    let Reading { url, limits, counted, run, lent } = reading;
    #[cfg(not(feature = "wasm"))]
    let Reading { url, limits, counted, run } = reading;
    if url.is_empty() {
        return Err(format!("the file module \"{adapter_type}\" answered resolveFileRef with no url").into());
    }
    #[cfg(feature = "wasm")]
    if let Reach::Component(module) = reach {
        component_may_fetch(module, adapter_type, url, lent)?;
    }
    http_get(url, limits, &HostRead { rate: counted, run }).await
}

/// What a file's URL is read for: the whole read ends within `limits.within` and takes at most `limits.bytes` of
/// body; each try asks `counted` for a place first, for a module that counts its requests.
#[derive(Clone, Copy)]
struct Reading<'a> {
    url: &'a str,
    limits: module_transport::Limits,
    counted: Option<&'a CountedRead>,
    /// The run the read is made for: each try it sends is one of its requests.
    run: Option<&'a crate::run_requests::RunRequests>,
    /// The origin the credential of the call that answered the URL lends that call
    /// (crate::externals::lent_to_a_call): the read reaches what that call could, and no other call's.
    #[cfg(feature = "wasm")]
    lent: Option<&'a module_component::Origin>,
}

/// What each try of the host's read of a link asks and counts: a place at the module's limits, when it counts
/// each request, and one of the run's requests, for every module.
struct HostRead<'a> {
    rate: Option<&'a CountedRead>,
    run: Option<&'a crate::run_requests::RunRequests>,
}

impl module_transport::EachTry for HostRead<'_> {
    type Held = Option<crate::request_gate::Place>;

    async fn before(&self, by: std::time::Instant) -> Result<Self::Held, module_transport::Failure> {
        let place = match self.rate {
            Some(rate) => Some(module_transport::EachTry::before(rate, by).await?),
            None => None,
        };
        // Checked before the read began: a try sent again after it crossed the limit is still counted, and sent.
        if let Some(run) = self.run {
            run.add(1);
        }
        Ok(place)
    }

    fn after(&self, place: Self::Held, result: &Result<module_transport::Answer, module_transport::Failure>) {
        if let (Some(rate), Some(place)) = (self.rate, place) {
            module_transport::EachTry::after(rate, place, result);
        }
    }
}

/// A read the host makes for a module that counts each request: every try, the first and each one sent again,
/// asks the module's limits for a place as the module's own requests do, and a 429 (or a 503 that names a
/// wait) it is answered holds the module's throttle key.
struct CountedRead {
    asking: crate::request_gate::Asking,
    /// Ends with the read, releasing a place a try still holds.
    _ticket: crate::request_gate::CallTicket,
}

impl module_transport::EachTry for CountedRead {
    type Held = crate::request_gate::Place;

    async fn before(&self, by: std::time::Instant) -> Result<crate::request_gate::Place, module_transport::Failure> {
        let by = std::time::Instant::now().checked_add(crate::request_gate::request_wait()).map_or(by, |most| most.min(by));
        // A limiter that never answers is cut at the same time a refusal would come.
        match tokio::time::timeout_at(by.into(), self.asking.place(by)).await {
            Ok(Ok(place)) => Ok(place),
            Ok(Err(refused)) => Err(module_transport::Failure::NoPlace(refused.text().to_owned())),
            Err(_) => Err(module_transport::Failure::NoPlace(format!("listen-fire stopped waiting for a place for this request: the limits {} gave it no place in time", self.asking.whose()))),
        }
    }

    fn after(&self, place: crate::request_gate::Place, result: &Result<module_transport::Answer, module_transport::Failure>) {
        match result {
            Ok(answer) => place.answered_with(answer.status, answer.retry_after.as_deref()),
            Err(_) => drop(place),
        }
    }
}

/// Refused, as `wasi:http` refuses the component itself, unless `url` is an
/// http or https URL to a host the component may reach (never a module's
/// socket), whose host and port are the ones `http_get` connects to.
#[cfg(feature = "wasm")]
fn component_may_fetch(module: &module_component::ComponentModule, adapter_type: &str, url: &str, lent: Option<&module_component::Origin>) -> Result<(), String> {
    use crate::module_transport::Address;
    let refused = |what: &str| format!("the file module \"{adapter_type}\" answered: this module may not reach {what}: the host refused the request");
    let scheme = url.split_once(':').map_or("", |(scheme, _)| scheme);
    if scheme != "http" && scheme != "https" {
        return Err(refused(&format!("anything over {scheme}")));
    }
    let Ok(uri) = url.parse::<hyper::Uri>() else { return Err(refused("a URL that does not parse")) };
    let host = uri.host().unwrap_or_default().trim_start_matches('[').trim_end_matches(']');
    let connected = match Address::parse(url) {
        Ok(Address::Tcp { tls, host: connected, port, .. }) => {
            tls == (scheme == "https") && connected.eq_ignore_ascii_case(host) && uri.port_u16().unwrap_or(if tls { 443 } else { 80 }) == port
        }
        _ => false,
    };
    // Said only of an origin the module may reach, so a refusal of a host it may not reach says what it always did.
    if module_component::holds_user_info(&uri) && module.may_reach(&uri, lent) {
        let origin = module_component::Origin::of(url).map_or_else(|| host.to_owned(), |origin| origin.to_string());
        return Err(format!("the file module \"{adapter_type}\" answered: the file at {origin} has a user name or password in its url, so it is not fetched"));
    }
    if !(connected && module.may_reach(&uri, lent)) {
        return Err(refused(host));
    }
    Ok(())
}

/// A plain `GET` (over HTTP, HTTPS, or a module's socket: `http+unix://…`):
/// the body, read within `limits`, and its content type.
async fn http_get(url: &str, limits: module_transport::Limits, each: &impl module_transport::EachTry) -> Result<(Vec<u8>, Option<String>), module_transport::Failure> {
    use module_transport::Failure;
    let retrying = module_transport::Retrying { url, headers: &[], limits, retries: module_transport::Retries::default() };
    // A link can hold the vendor's signed token: the address parser names the address it refused, so the link is taken out of what is said.
    let answer = module_transport::get_retrying_asking(retrying, each).await.map_err(|failure| match failure {
        Failure::Other(message) => Failure::Other(message.replace(url, "the link")),
        Failure::Unreached(message) => Failure::Unreached(message.replace(url, "the link")),
        other => other,
    })?;
    if !(200..300).contains(&answer.status) {
        return Err(Failure::Status(answer.status));
    }
    Ok((Vec::from(answer.body), answer.content_type))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_file_read_through_a_link_at_its_folder_tells_the_run_no_host_path() {
        let dir = std::env::temp_dir().join(format!("lf-remote-read-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let documents = crate::documents::Documents::new(&dir);
        let stored = documents.put("local", b"abc", "a.txt", "text/plain").unwrap();
        let uri = stored.get("source").and_then(|source| source.get("objectUri")).and_then(Js::as_str).unwrap().to_string();
        let own = std::fs::read_dir(dir.join("files/movement-files/local")).unwrap().next().unwrap().unwrap().path();
        let outside = dir.join("outside");
        std::fs::rename(&own, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, &own).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let failure = runtime.block_on(read_stored(&documents, "local", &uri)).unwrap_err();
        let text = failure.message().to_string();
        assert!(!text.contains(dir.file_name().unwrap().to_str().unwrap()), "{text}");
        assert!(text.contains("the operator's log has the detail"), "{text}");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn only_file_under(dir: &std::path::Path) -> std::path::PathBuf {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                return only_file_under(&path);
            }
            return path;
        }
        panic!("no file under {}", dir.display());
    }

    #[test]
    fn a_stored_copys_size_is_asked_of_the_store_and_a_size_past_the_limit_is_refused_by_that_size() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lf-remote-size-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let documents = crate::documents::Documents::new(&dir);
        let stored = documents.put("local", &vec![b'x'; 3 << 20], "a.bin", "application/octet-stream").unwrap();
        let uri = stored.get("source").and_then(|source| source.get("objectUri")).and_then(Js::as_str).unwrap().to_string();
        let path = only_file_under(&dir.join("files/movement-files/local"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(stored_size(&documents, "local", &uri).unwrap(), 3 << 20, "no body was read: the body cannot be");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        assert!(runtime.block_on(read_stored(&documents, "local", &uri)).is_err(), "a read of the body fails on the same file");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(crate::documents::MAX_FILE_BYTES + 1).unwrap();
        let refused = stored_size(&documents, "local", &uri).unwrap_err();
        assert!(refused.message().contains("is over the limit of 104857600 bytes"), "{}", refused.message());
        file.set_len(crate::documents::MAX_FILE_BYTES).unwrap();
        assert_eq!(stored_size(&documents, "local", &uri).unwrap(), crate::documents::MAX_FILE_BYTES, "a file of exactly the limit passes");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn file_made(url: Option<&str>, source: Option<&str>) -> Obj {
        let mut file = obj! { "__brand" => Js::str("FileRef"), "name" => Js::str("a.pdf") };
        if let Some(url) = url {
            file.insert("url".into(), Js::str(url));
        }
        if let Some(handle) = source {
            file.insert("source".into(), Js::Obj(obj! { "ownerAdapterType" => Js::str("mailgun"), "handle" => Js::str(handle) }));
        }
        file
    }

    #[test]
    fn a_file_with_an_owner_is_stored_for_a_write_whether_or_not_it_carries_a_link() {
        assert!(is_stored_for_a_write(&file_made(None, Some("h"))), "an owner only");
        assert!(is_stored_for_a_write(&file_made(Some("https://host.example/a"), Some("h"))), "an owner and a link");
        assert!(!is_stored_for_a_write(&file_made(Some("https://host.example/a"), None)), "a link only goes as its link");
        assert!(!is_stored_for_a_write(&file_made(None, None)), "neither goes as its metadata");
    }

    /// Two walks find a call's files: this module's (which files a write sends, to rewrite each in
    /// the wire's spelling) and the lending's (which files the module may read, over the rewritten
    /// value). A file the first rewrites and the second misses would be one the module is sent and
    /// cannot read back. They cannot be one walk today: the first reads the engine's own value (a
    /// file there is a variant, and the rewrite keeps its order), the second the JSON the envelope
    /// carries (a file there is any record shaped as one).
    #[cfg(feature = "wasm")]
    #[test]
    fn every_file_a_write_rewrites_is_in_the_set_the_call_may_read() {
        let file = |name: &str| Hv::File { id: 0, descriptor: obj! { "name" => Js::str(name) } };
        let list = |items: Vec<Hv>| Hv::List(items);
        let record = |entries: Vec<(&str, Hv)>| Hv::Obj(entries.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
        let shapes = vec![
            ("at the top", file("a")),
            ("in a list", list(vec![Hv::Str("x".into()), file("a"), Hv::Null])),
            ("two levels down in a record", record(vec![("outer", record(vec![("inner", file("a"))]))])),
            ("two files", record(vec![("first", file("a")), ("second", file("b"))])),
            ("the same file twice", record(vec![("one", file("a")), ("again", list(vec![file("a")]))])),
            ("a list inside a record", record(vec![("Docs", list(vec![record(vec![("f", file("a"))]), file("b")])), ("n", Hv::Num(1.into()))])),
            ("no file", record(vec![("plain", Hv::Str("lf-files:x".into()))])),
        ];
        for (shape, value) in shapes {
            let mut rewritten = Vec::new();
            collect_files(&value, &mut rewritten);
            let wired: Vec<Js> = rewritten.iter().map(|descriptor| Js::Obj(obj! { "__brand" => Js::str("FileRef") }.into_iter().chain(descriptor.clone()).collect())).collect();
            let sent = json_of_js(&rebuild_with_files(&value, &mut wired.clone().into_iter()));
            let readable = crate::files_lending::file_values(&sent);
            assert_eq!(readable, wired.iter().map(json_of_js).collect::<Vec<_>>(), "{shape}");
        }
    }

    #[test]
    fn only_the_hosts_own_vendor_file_failure_ends_a_read_and_a_module_error_of_the_same_name_does_not() {
        let own = CallFailure::VendorFile("the vendor answered 404 for the file \"a.txt\"".into());
        let lookalike = CallFailure::Adapter { message: "x".into(), name: Some(VENDOR_FILE_REFUSED.into()), status: None, code: None, refusal: None, unanswered: false };
        assert!(own.is_vendor_file_refused());
        assert!(!lookalike.is_vendor_file_refused());
        assert_eq!(own.answer().to_json(), r#"{"kind":"adapter_error","message":"the vendor answered 404 for the file \"a.txt\"","name":"VendorFileRefused"}"#);
    }

    #[test]
    fn a_write_that_could_not_fetch_its_vendor_file_was_not_applied_and_keeps_its_name() {
        use crate::segment::WriteOutcome;
        let failed = CallFailure::VendorFile("the vendor answered 404 for the file \"a.txt\"".into());
        assert_eq!(WriteOutcome::of_failed("createRecord", &failed), None, "before: the program is told nothing of the write");
        let sent_nothing = failed.before_the_write_was_sent();
        assert_eq!(WriteOutcome::of_failed("createRecord", &sent_nothing), Some(WriteOutcome::NotApplied));
        assert_eq!(sent_nothing.name(), Some(VENDOR_FILE_REFUSED));
        assert_eq!(sent_nothing.message(), "the vendor answered 404 for the file \"a.txt\"");
        let limit = CallFailure::RequestLimit { message: "stop".into(), sent: false };
        assert_eq!(limit.clone().before_the_write_was_sent(), limit);
    }

    #[test]
    fn a_link_the_host_cannot_use_is_not_in_what_is_said_of_it() {
        on_one_thread(async {
            let limits = module_transport::Limits { bytes: 10, within: std::time::Duration::from_secs(2) };
            let refused = http_get("ftp://vendor.example/a?sig=SIGNED-TOKEN", limits, &module_transport::Unasked).await.unwrap_err();
            let said = String::from(refused);
            assert!(said.contains("the link") && !said.contains("SIGNED-TOKEN") && !said.contains("vendor.example"), "{said}");
        });
    }

    #[test]
    fn a_failure_answers_as_an_adapter_call_error() {
        let limit = CallFailure::RequestLimit { message: "stop".into(), sent: false };
        assert_eq!(limit.answer().to_json(), r#"{"kind":"request_limit","message":"stop","name":"RunRequestLimitExceeded"}"#);
        assert_eq!(limit.name(), Some("RunRequestLimitExceeded"));
        let failed: CallFailure = RpcError::Transport { status: 502, method: "describe".into() }.into();
        assert_eq!(
            failed.answer().to_json(),
            r#"{"kind":"adapter_error","message":"Remote adapter transport error (HTTP 502) for method \"describe\"","name":"RemoteTransportError","detail":{"status":502}}"#
        );
    }

    fn protocol_failure(refusal: Option<&str>) -> CallFailure {
        RpcError::Protocol {
            code: "write_not_applied".into(),
            message: "Held for case C-7".into(),
            method: "updateRecord".into(),
            refusal: refusal.map(|r| Js::parse(r.as_bytes()).unwrap()),
        }
        .into()
    }

    #[test]
    fn a_refusal_on_the_wire_reaches_the_engine_detail() {
        let failed = protocol_failure(Some(r#"{"kind":"LegalHold","fields":{"caseId":"C-7"}}"#));
        assert_eq!(
            failed.answer().to_json(),
            r#"{"kind":"adapter_error","message":"Remote adapter error for method \"updateRecord\": write_not_applied (LegalHold) — Held for case C-7","name":"RemoteProtocolError","detail":{"code":"write_not_applied","refusal":{"kind":"LegalHold","message":"Held for case C-7","fields":{"caseId":"C-7"}}}}"#
        );
        assert_eq!(failed.refusal_kind(), Some("LegalHold"));
    }

    #[test]
    fn a_failure_without_a_refusal_answers_as_today() {
        // Today the detail held only the status; the module's code now rides beside it, and nothing else is added.
        let failed = protocol_failure(None);
        assert_eq!(
            failed.answer().to_json(),
            r#"{"kind":"adapter_error","message":"Remote adapter error for method \"updateRecord\": write_not_applied — Held for case C-7","name":"RemoteProtocolError","detail":{"code":"write_not_applied"}}"#
        );
        assert_eq!(failed.refusal_kind(), None);
        let transport: CallFailure = RpcError::Transport { status: 502, method: "describe".into() }.into();
        assert!(transport.answer().get("detail").and_then(|d| d.get("refusal")).is_none());
    }

    #[test]
    fn a_refusal_that_is_not_an_object_with_a_non_empty_text_kind_is_none() {
        for refusal in [r#"{"kind":7}"#, r#"{"kind":""}"#, r#"{"fields":{}}"#, r#"["LegalHold"]"#, r#""LegalHold""#, "null"] {
            let failed = protocol_failure(Some(refusal));
            assert_eq!(failed.refusal_kind(), None, "{refusal}");
            assert_eq!(
                failed.answer().to_json(),
                r#"{"kind":"adapter_error","message":"Remote adapter error for method \"updateRecord\": write_not_applied — Held for case C-7","name":"RemoteProtocolError","detail":{"code":"write_not_applied"}}"#,
                "{refusal}"
            );
        }
    }

    #[test]
    fn a_refusal_has_its_fields_as_an_object_whatever_the_module_sent() {
        for refusal in [r#"{"kind":"LegalHold"}"#, r#"{"kind":"LegalHold","fields":"C-7"}"#, r#"{"kind":"LegalHold","fields":["C-7"]}"#, r#"{"kind":"LegalHold","fields":null}"#] {
            let detail = protocol_failure(Some(refusal)).answer().get("detail").and_then(|d| d.get("refusal")).unwrap().to_json();
            assert_eq!(detail, r#"{"kind":"LegalHold","message":"Held for case C-7","fields":{}}"#, "{refusal}");
        }
    }

    #[test]
    fn an_update_that_says_nothing_of_its_parent_reads_unsupported() {
        let input = Js::parse(br#"{"parentLinks":[{"edgeName":"e"}]}"#).unwrap();
        let result = Js::parse(br#"{"adapterType":"a","externalId":"1","data":{}}"#).unwrap();
        assert_eq!(with_association(result.clone(), &input).get("association").and_then(Js::as_str), Some("unsupported"));
        let none = Js::parse(br#"{"parentLinks":[]}"#).unwrap();
        assert_eq!(with_association(result, &none).get("association").and_then(Js::as_str), Some("none"));
    }

    /// The hello fixture as a component reaching api.airtable.com and `user`
    /// (crates/module-component/tests/fixture/hello, built with module-kit's tools).
    #[cfg(feature = "wasm")]
    fn reading(url: &str) -> Reading<'_> {
        Reading { url, limits: module_transport::Limits { bytes: crate::documents::MAX_FILE_BYTES, within: std::time::Duration::from_secs(30) }, counted: None, run: None, lent: None }
    }

    /// The hello fixture, lent the addresses in `lent` (each its scheme, host and port).
    #[cfg(feature = "wasm")]
    fn hello(lent: &[&str]) -> Reach {
        static BUILT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        let wasm = BUILT.get_or_init(|| {
            let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/hello/build.mjs");
            let output = std::process::Command::new("node").arg(&script).output().expect("running node (needs Node and `pnpm install`)");
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            std::path::PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
        });
        let reaches = module_component::Reaches { declared: vec!["api.airtable.com".into()], origins: lent.iter().filter_map(|url| module_component::Origin::of(url)).collect(), address_field: None, any_host: false };
        Reach::Component(std::rc::Rc::new(module_component::ComponentModule::load(wasm, module_component::Loading::new(reaches, module_component::Declared { state: module_component::Declaration::Declared, files: module_component::Declaration::Declared })).unwrap()))
    }

    /// Answers every connection `hi`, once it has read the request; how many it took.
    #[cfg(feature = "wasm")]
    fn answering<S>(mut accept: impl FnMut() -> std::pin::Pin<Box<dyn Future<Output = S>>> + 'static) -> std::rc::Rc<Cell<usize>>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + 'static,
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let accepted = std::rc::Rc::new(Cell::new(0));
        let counted = accepted.clone();
        tokio::task::spawn_local(async move {
            loop {
                let mut stream = accept().await;
                counted.set(counted.get() + 1);
                let _ = stream.read(&mut [0u8; 4096]).await;
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi").await;
            }
        });
        accepted
    }

    fn on_one_thread<F: Future>(future: F) -> F::Output {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, future)
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_components_file_is_fetched_only_as_the_component_could_fetch_it() {
        on_one_thread(async {
            let listener = std::rc::Rc::new(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
            let port = listener.local_addr().unwrap().port();
            let accepted = answering(move || {
                let listener = listener.clone();
                Box::pin(async move { listener.accept().await.unwrap().0 })
            });
            let url = format!("http://127.0.0.1:{port}/file");
            let refused: String = fetch_owned_file(&hello(&[]), "hello", reading(&url)).await.unwrap_err().into();
            assert_eq!(refused, "the file module \"hello\" answered: this module may not reach 127.0.0.1: the host refused the request");
            assert_eq!(accepted.get(), 0);
            // The user's own host is the component's to reach, so its file is fetched.
            assert_eq!(fetch_owned_file(&hello(&[&url]), "hello", reading(&url)).await.unwrap().0, b"hi");
            assert_eq!(accepted.get(), 1);
            // The address the answering call's credential lends is that call's to reach, and another call's is not.
            let own = module_component::Origin::of(&url);
            assert_eq!(fetch_owned_file(&hello(&[]), "hello", Reading { lent: own.as_ref(), ..reading(&url) }).await.unwrap().0, b"hi");
            assert_eq!(accepted.get(), 2);
            let other = module_component::Origin::of("http://127.0.0.1:1");
            let refused: String = fetch_owned_file(&hello(&[]), "hello", Reading { lent: other.as_ref(), ..reading(&url) }).await.unwrap_err().into();
            assert_eq!(refused, "the file module \"hello\" answered: this module may not reach 127.0.0.1: the host refused the request");
            assert_eq!(accepted.get(), 2);
            // A served module's file is fetched as before.
            assert_eq!(fetch_owned_file(&Reach::Url("http://127.0.0.1:1".into()), "hello", reading(&url)).await.unwrap().0, b"hi");
        });
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_components_file_whose_url_holds_a_user_name_or_password_is_not_fetched_and_the_refusal_names_the_origin_only() {
        on_one_thread(async {
            let listener = std::rc::Rc::new(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
            let port = listener.local_addr().unwrap().port();
            let accepted = answering(move || {
                let listener = listener.clone();
                Box::pin(async move { listener.accept().await.unwrap().0 })
            });
            let url = format!("http://ann:hunter2@127.0.0.1:{port}/file?sig=k");
            let own = format!("http://127.0.0.1:{port}");
            let refused: String = fetch_owned_file(&hello(&[&own]), "hello", reading(&url)).await.unwrap_err().into();
            assert_eq!(refused, format!("the file module \"hello\" answered: the file at {own} has a user name or password in its url, so it is not fetched"));
            assert!(!refused.contains("ann") && !refused.contains("hunter2") && !refused.contains("sig=k") && !refused.contains("/file"), "{refused}");
            assert_eq!(accepted.get(), 0);
        });
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_file_over_the_bound_is_refused_whoever_asks_for_it() {
        on_one_thread(async {
            let listener = std::rc::Rc::new(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
            let port = listener.local_addr().unwrap().port();
            answering(move || {
                let listener = listener.clone();
                Box::pin(async move { listener.accept().await.unwrap().0 })
            });
            // The same read an ordinary file read makes: its answer declares 2 bytes, and the bound is 1.
            let over = fetch_owned_file(&Reach::Url("http://127.0.0.1:1".into()), "hello", Reading { url: &format!("http://127.0.0.1:{port}/file"), limits: module_transport::Limits { bytes: 1, within: std::time::Duration::from_secs(30) }, counted: None, run: None, lent: None }).await;
            assert!(matches!(over, Err(module_transport::Failure::OverTheBound { declared: Some(2) })), "{over:?}");
        });
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_file_answered_with_no_url_is_refused_by_name() {
        on_one_thread(async {
            let refused: String = fetch_owned_file(&hello(&["http://127.0.0.1:1"]), "hello", reading("")).await.unwrap_err().into();
            assert_eq!(refused, "the file module \"hello\" answered resolveFileRef with no url");
            let served: String = fetch_owned_file(&Reach::Url("http://127.0.0.1:1".into()), "hello", reading("")).await.unwrap_err().into();
            assert_eq!(served, "the file module \"hello\" answered resolveFileRef with no url");
        });
    }

    #[cfg(all(feature = "wasm", unix))]
    #[test]
    fn a_components_file_at_a_module_socket_is_refused() {
        on_one_thread(async {
            let dir = std::env::temp_dir().join(format!("lf-component-file-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let socket = dir.join("module.sock");
            let _ = std::fs::remove_file(&socket);
            let listener = std::rc::Rc::new(tokio::net::UnixListener::bind(&socket).unwrap());
            let accepted = answering(move || {
                let listener = listener.clone();
                Box::pin(async move { listener.accept().await.unwrap().0 })
            });
            let url = format!("http+unix://{}/file", crate::http_out::encode_uri_component(&socket.display().to_string()));
            let refused: String = fetch_owned_file(&hello(&["http://127.0.0.1:1", "http://localhost:1"]), "hello", reading(&url)).await.unwrap_err().into();
            assert_eq!(refused, "the file module \"hello\" answered: this module may not reach anything over http+unix: the host refused the request");
            assert_eq!(accepted.get(), 0);
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    /// A vendor on 127.0.0.1 answering every request with `answer`; how many requests it took.
    #[cfg(feature = "wasm")]
    async fn vendor(answer: &'static str) -> (u16, std::rc::Rc<Cell<usize>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let taken = std::rc::Rc::new(Cell::new(0));
        let counted = taken.clone();
        tokio::task::spawn_local(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0u8; 4096]).await;
                counted.set(counted.get() + 1);
                let _ = stream.write_all(answer.as_bytes()).await;
            }
        });
        (port, taken)
    }

    /// The places of `@acme/crm` under credential `alice_crm` at `limits`: a module's own call's, or the host's read's.
    #[cfg(feature = "wasm")]
    fn places(limits: &[crate::limiter::DeclaredLimit], limiter: &std::sync::Arc<dyn crate::limiter::Limiter>) -> (crate::request_gate::Asking, crate::request_gate::CallTicket) {
        use crate::request_gate::tests::{CREDENTIAL, MODULE, caller};
        crate::request_gate::Asking::open(crate::request_gate::Opening { module: MODULE, credential: Some(CREDENTIAL), request: caller().request(limits), limiter: limiter.clone() }).unwrap()
    }

    #[cfg(feature = "wasm")]
    fn counted_reading<'a>(url: &'a str, within: std::time::Duration, counted: &'a CountedRead) -> Reading<'a> {
        Reading { url, limits: module_transport::Limits { bytes: crate::documents::MAX_FILE_BYTES, within }, counted: Some(counted), run: None, lent: None }
    }

    #[cfg(feature = "wasm")]
    fn concurrent_1() -> [crate::limiter::DeclaredLimit; 1] {
        [crate::limiter::DeclaredLimit { scope: crate::limiter::Scope::Credential, rate: None, concurrent: Some(1) }]
    }

    #[cfg(feature = "wasm")]
    fn memory_limiter() -> std::sync::Arc<dyn crate::limiter::Limiter> {
        std::sync::Arc::new(crate::limiter::MemoryLimiter::with_random(|| 0.0))
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn the_hosts_read_of_a_link_waits_for_a_place_while_the_modules_own_request_holds_the_one() {
        on_one_thread(async {
            let (port, taken) = vendor("HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi").await;
            let limiter = memory_limiter();
            let (own, _call) = places(&concurrent_1(), &limiter);
            let in_flight = own.place(std::time::Instant::now() + std::time::Duration::from_secs(60)).await.ok().expect("the module's own request's place");
            let (asking, ticket) = places(&concurrent_1(), &limiter);
            let read = CountedRead { asking, _ticket: ticket };
            let url = format!("http://127.0.0.1:{port}/file");
            let reach = hello(&[&url]);
            let reading = fetch_owned_file(&reach, "hello", counted_reading(&url, std::time::Duration::from_secs(30), &read));
            let answering = async {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                assert_eq!(taken.get(), 0, "the host read the link while the module's own request held the one place");
                drop(in_flight);
            };
            let (read, ()) = tokio::join!(reading, answering);
            assert_eq!(read.unwrap().0, b"hi");
            assert_eq!(taken.get(), 1);
        });
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_429_on_the_hosts_read_of_a_link_holds_the_credentials_next_request() {
        on_one_thread(async {
            let (port, taken) = vendor("HTTP/1.1 429 Too Many Requests\r\nretry-after: 5\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
            let limiter = memory_limiter();
            let (asking, ticket) = places(&concurrent_1(), &limiter);
            let read = CountedRead { asking, _ticket: ticket };
            let url = format!("http://127.0.0.1:{port}/file");
            // Shorter than the wait the vendor names, so the read is not sent again.
            let failed = fetch_owned_file(&hello(&[&url]), "hello", counted_reading(&url, std::time::Duration::from_secs(2), &read)).await;
            assert!(matches!(failed, Err(module_transport::Failure::Status(429))), "{failed:?}");
            assert_eq!(taken.get(), 1);
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let (own, _call) = places(&concurrent_1(), &limiter);
            let Err(crate::request_gate::Refused::PastCeiling(held)) = own.place(std::time::Instant::now() + std::time::Duration::from_secs(1)).await else {
                panic!("the module's next request was given a place inside the vendor's 5 s")
            };
            assert!(held.contains("the next place opens in"), "{held}");
        });
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn the_hosts_read_of_a_link_that_gets_no_place_in_time_fails_by_name_unsent() {
        on_one_thread(async {
            let (port, taken) = vendor("HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi").await;
            let limiter = memory_limiter();
            let (own, _call) = places(&concurrent_1(), &limiter);
            let _in_flight = own.place(std::time::Instant::now() + std::time::Duration::from_secs(60)).await.ok().expect("the module's own request's place");
            let (asking, ticket) = places(&concurrent_1(), &limiter);
            let read = CountedRead { asking, _ticket: ticket };
            let url = format!("http://127.0.0.1:{port}/file");
            let reach = hello(&[&url]);
            let began = std::time::Instant::now();
            let failed = fetch_owned_file(&reach, "hello", counted_reading(&url, std::time::Duration::from_secs(1), &read)).await;
            let Err(module_transport::Failure::NoPlace(why)) = failed else { panic!("the read was not refused a place: {failed:?}") };
            assert!(why.contains("\"@acme/crm\"") && why.contains("\"alice_crm\""), "{why}");
            assert!(began.elapsed() < std::time::Duration::from_secs(5), "{:?}", began.elapsed());
            assert_eq!(taken.get(), 0, "the vendor saw a read that had no place");
        });
    }

    #[test]
    fn a_file_read_back_is_named_as_one_this_install_owns() {
        let read = Js::parse(br#"{"name":"r.pdf","url":"http://crm/r","source":{"ownerAdapterType":"crm","handle":"h1"}}"#).unwrap();
        assert_eq!(
            owned_file("crm", "acme", &read).to_json(),
            r#"{"__brand":"FileRef","name":"r.pdf","url":"http://crm/r","source":{"adapterType":"crm","credentialId":"acme","handle":"h1"}}"#
        );
        assert_eq!(owned_file("crm", "acme", &Js::str("x")), Js::str("x"));
    }
}
