//! An adapter: a system a movement connects to, reads and writes
//! (docs/contracts/adapter-protocol.md, "Methods"). The nine required
//! methods are this trait's; a read-only source or a pure sink leaves the
//! defaulted ones alone. An optional method (`poll`, `preprocessInbound`,
//! `awaitKeys`, …) is declared in the manifest and answered by
//! [`Adapter::optional`]. An adapter with listenable edges answers
//! `awaitKeys` and reports what lands on them as `arrivals` beside the events
//! of the delivery it reads (adapter protocol 2.5). From 2.6 an arrival on a
//! root edge names no key, and one may carry the records of earlier hops it
//! declares (`parents`), the record it is `about`, the listen it is `notFor`,
//! whether it applied the listen's filter (`takenApplied`) and when it
//! happened at its provider (`occurredAt`), and its landing and parents may
//! name the fields it could not read (`unknown`); a module
//! that reports one states `protocolMinor: 6`.

use std::future::Future;

use module_wire::json::{Js, Obj};
use serde::{Deserialize, Serialize};

use crate::context::{Answer, Ctx, ModuleError, from_js, to_js};
use crate::module::{LocalFuture, Module, manifest_frame};

/// The methods every adapter answers (beside `manifest`).
pub const REQUIRED_METHODS: &[&str] =
    &["listEntryPoints", "describe", "resolveEntity", "getFieldValue", "getRelated", "createRecord", "updateRecord", "deleteRecord"];

/// What an adapter declares about itself.
#[derive(Debug, Clone)]
pub struct AdapterManifest {
    /// The slug a movement imports; it must be the install's name.
    pub adapter_type: String,
    /// `webhook` when the system announces events; `poll` when it is polled.
    pub supported_triggers: Vec<String>,
    /// The optional methods it implements, answered by [`Adapter::optional`].
    pub optional_methods: Vec<String>,
    /// Every other declaration, written into the manifest as given:
    /// `credentials`, `inbound`, `poll`, `settings`, `limits`,
    /// `listenSettingsBecome`, `runtimeCapabilities`, `resendWindowSeconds`, …
    pub declarations: Obj,
}

impl AdapterManifest {
    pub fn new(adapter_type: impl Into<String>) -> AdapterManifest {
        AdapterManifest { adapter_type: adapter_type.into(), supported_triggers: Vec::new(), optional_methods: Vec::new(), declarations: Obj::new() }
    }

    pub fn triggers<S: Into<String>>(mut self, triggers: impl IntoIterator<Item = S>) -> AdapterManifest {
        self.supported_triggers = triggers.into_iter().map(Into::into).collect();
        self
    }

    pub fn optional<S: Into<String>>(mut self, methods: impl IntoIterator<Item = S>) -> AdapterManifest {
        self.optional_methods = methods.into_iter().map(Into::into).collect();
        self
    }

    pub fn declare(mut self, key: impl Into<String>, value: Js) -> AdapterManifest {
        self.declarations.insert(key.into(), value);
        self
    }

    /// What the system is, in a sentence or two: shown when an author hovers the adapter.
    pub fn description(self, text: impl Into<String>) -> AdapterManifest {
        self.declare("description", Js::Str(text.into()))
    }
}

/// How the host hands a record back: its type, the id the adapter minted
/// and the `data` it attached.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_type: Option<String>,
    pub record_type: Option<String>,
    pub identity: Identity,
    /// `originRef`, `evidence`, `resources`: an adapter may ignore them.
    #[serde(flatten)]
    pub rest: Obj,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum Identity {
    Stable {
        record_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<Js>,
    },
    Unstable {
        /// The system's root position (a walk from the connection) carries none.
        #[serde(default = "no_data")]
        data: Js,
    },
}

fn no_data() -> Js {
    Js::Null
}

impl Position {
    /// A record this adapter holds, by its id, with the data a movement reads off it.
    pub fn stable(adapter_type: &str, record_type: &str, record_id: impl Into<String>, data: Obj) -> Position {
        Position {
            adapter_type: Some(adapter_type.into()),
            record_type: Some(record_type.into()),
            identity: Identity::Stable { record_id: record_id.into(), data: Some(Js::Obj(data)) },
            rest: Obj::new(),
        }
    }

    pub fn record_id(&self) -> Option<&str> {
        match &self.identity {
            Identity::Stable { record_id, .. } => Some(record_id),
            Identity::Unstable { .. } => None,
        }
    }

    pub fn data(&self) -> Option<&Js> {
        match &self.identity {
            Identity::Stable { data, .. } => data.as_ref(),
            Identity::Unstable { data } => Some(data),
        }
    }

    /// A field of the attached data.
    pub fn field(&self, field_id: &str) -> Option<&Js> {
        self.data()?.get(field_id)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryPoint {
    pub type_id: String,
    pub display_name: String,
    /// Movements may create this type.
    pub writable: bool,
    /// Movements may enumerate it from the root.
    pub readable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// `collectionName`, and, for a root edge a listen starts at,
    /// `listenable` with what a listenable [`Reference`] declares.
    #[serde(flatten)]
    pub rest: Obj,
}

impl EntryPoint {
    /// About how many records the collection holds in a connected account,
    /// as a rough order of magnitude. The checker warns on a walk that reads
    /// all of a collection of 10,000 or more, or of one that states none.
    pub fn expected_records(mut self, records: u64) -> EntryPoint {
        self.rest.insert("expectedRecords".into(), Js::Num(records.into()));
        self
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeDescriptor {
    pub type_id: String,
    pub display_name: String,
    pub fields: Vec<Field>,
    pub references: Vec<Reference>,
    /// `deleteRecord` removes a record of this type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deletable: Option<bool>,
    #[serde(flatten)]
    pub rest: Obj,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub field_id: String,
    pub display_name: String,
    /// `string`, `number`, `boolean`, `date`, `file`, `json`, `enum`, or
    /// `owned` (a scalar the module parses, named in `rest`'s `owned: { name,
    /// allowPattern?, format? }`).
    pub kind: String,
    pub writable: bool,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cardinality: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enum_values: Option<Vec<String>>,
    #[serde(flatten)]
    pub rest: Obj,
}

impl Field {
    /// A field of `kind`, named the same for display.
    pub fn new(field_id: &str, kind: &str, writable: bool, required: bool) -> Field {
        Field {
            field_id: field_id.into(),
            display_name: field_id.into(),
            kind: kind.into(),
            writable,
            required,
            cardinality: None,
            enum_values: None,
            rest: Obj::new(),
        }
    }

    /// What the field holds: shown when an author hovers it.
    pub fn description(mut self, text: impl Into<String>) -> Field {
        self.rest.insert("description".into(), Js::Str(text.into()));
        self
    }
}

impl TypeDescriptor {
    /// A way a write of this type may be refused, which a program may handle
    /// by its kind. Declared once per kind.
    pub fn refuses(mut self, refusal: Refusal) -> TypeDescriptor {
        match self.rest.get_mut("refusals") {
            Some(Js::Arr(declared)) => declared.push(refusal.descriptor()),
            _ => {
                self.rest.insert("refusals".into(), Js::Arr(vec![refusal.descriptor()]));
            }
        }
        self
    }

    /// What a record of this type is: shown when an author hovers it.
    pub fn description(mut self, text: impl Into<String>) -> TypeDescriptor {
        self.rest.insert("description".into(), Js::Str(text.into()));
        self
    }
}

/// What a refusal says of itself in one of its fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalFieldKind {
    String,
    Number,
    Boolean,
    Date,
    Datetime,
}

impl RefusalFieldKind {
    fn name(self) -> &'static str {
        match self {
            RefusalFieldKind::String => "string",
            RefusalFieldKind::Number => "number",
            RefusalFieldKind::Boolean => "boolean",
            RefusalFieldKind::Date => "date",
            RefusalFieldKind::Datetime => "datetime",
        }
    }
}

/// A way a write of a type may be refused, which a program may handle by its
/// `kind`: declared with [`TypeDescriptor::refuses`], answered with
/// [`ModuleError::write_refused`].
#[derive(Debug, Clone)]
pub struct Refusal {
    kind: String,
    description: String,
    fields: Obj,
}

impl Refusal {
    pub fn new(kind: &str, description: &str) -> Refusal {
        Refusal { kind: kind.into(), description: description.into(), fields: Obj::new() }
    }

    /// What the module says of the refusal: one value of `kind`.
    pub fn field(self, name: &str, kind: RefusalFieldKind) -> Refusal {
        self.declared(name, kind, None)
    }

    /// What the module says of the refusal: a list of values of `kind`.
    pub fn list_field(self, name: &str, kind: RefusalFieldKind) -> Refusal {
        self.declared(name, kind, Some("many"))
    }

    fn declared(mut self, name: &str, kind: RefusalFieldKind, cardinality: Option<&str>) -> Refusal {
        let mut field = Obj::new();
        field.insert("kind".into(), Js::str(kind.name()));
        if let Some(cardinality) = cardinality {
            field.insert("cardinality".into(), Js::str(cardinality));
        }
        self.fields.insert(name.into(), Js::Obj(field));
        self
    }

    fn descriptor(self) -> Js {
        let mut refusal = Obj::new();
        refusal.insert("kind".into(), Js::str(&self.kind));
        refusal.insert("description".into(), Js::str(&self.description));
        refusal.insert("fields".into(), Js::Obj(self.fields));
        Js::Obj(refusal)
    }
}

impl Reference {
    /// What walking the edge reaches: shown when an author hovers it.
    pub fn description(mut self, text: impl Into<String>) -> Reference {
        self.rest.insert("description".into(), Js::Str(text.into()));
        self
    }

    /// The edge always holds a record: with `cardinality: "one"` it holds
    /// exactly one, not one or none. The host refuses it beside `"many"`.
    pub fn never_empty(mut self) -> Reference {
        self.rest.insert("neverEmpty".into(), Js::Bool(true));
        self
    }
}

/// An edge to another type. Only an explicit `writable: true` allows
/// creating along it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub field_id: String,
    pub name: String,
    pub target_type_id: String,
    pub cardinality: String,
    pub direction: String,
    pub writable: bool,
    /// `readable`; `neverEmpty` (set by `never_empty`, beside `cardinality: "one"`);
    /// `listenable`, `cursor`, `identity`, `version`; and how a
    /// listen reads it: `delivery`, `pollEverySeconds`, `bounded`,
    /// `boundedBy`, `carries`, `scopedBy`, `attributes`, `addressed`,
    /// `membersChange` (docs/contracts/adapter-protocol.md, "Declaring a
    /// listenable edge").
    #[serde(flatten)]
    pub rest: Obj,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Describe {
    pub type_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveEntity {
    pub record: Obj,
    pub record_type: String,
    #[serde(default)]
    pub candidates: Vec<Js>,
    #[serde(default)]
    pub constraints: Option<Js>,
}

/// A record of this adapter's, as `resolveEntity` and the writes name it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordRef {
    pub adapter_type: String,
    pub external_id: String,
    pub record_type: String,
    pub data: Obj,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Candidates {
    pub candidates: Vec<RecordRef>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetFieldValue {
    pub position: Position,
    pub field_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetRelated {
    pub position: Position,
    pub field_id: String,
    #[serde(default)]
    pub direction: Option<String>,
    /// The fields the movement reads off the records, each as it would name
    /// it to `getFieldValue`: a hint a module may answer ([`Related::fields`])
    /// or ignore.
    #[serde(default)]
    pub fields: Vec<String>,
    /// `where`, `orderBy`, `limit`: hints the host applies again.
    #[serde(flatten)]
    pub hints: Obj,
}

impl GetRelated {
    /// `position`, answered with the value of each field the request names,
    /// read off the data it carries as the default
    /// [`Adapter::get_field_value`] reads it. Only for a module that keeps
    /// that default: a module whose field reader does more must answer what
    /// its reader would, or leave the field out to be asked.
    pub fn related(&self, position: Position) -> Related {
        let fields = (!self.fields.is_empty()).then(|| self.fields.iter().map(|name| (name.clone(), position.field(name).cloned().unwrap_or(Js::Null))).collect());
        Related { position, fields }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Related {
    pub position: Position,
    /// Values of fields the request named, by the names it sent: what
    /// `getFieldValue` would answer for each (null for an empty field). A
    /// name left out is asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<Obj>,
}

impl Related {
    /// A record, with no field values: each field it is read for is asked.
    pub fn new(position: Position) -> Related {
        Related { position, fields: None }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRecord {
    pub record_type: String,
    /// Keyed by the type's field display names.
    pub fields: Obj,
    #[serde(default)]
    pub mutation_context: Option<Js>,
    #[serde(default)]
    pub parent_links: Vec<Js>,
    /// `evidence`, `resources`, `bridgeToExternal`.
    #[serde(flatten)]
    pub rest: Obj,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRecord {
    pub external_id: String,
    pub record_type: String,
    pub fields: Obj,
    #[serde(default)]
    pub mutation_context: Option<Js>,
    #[serde(default)]
    pub parent_links: Vec<Js>,
    #[serde(flatten)]
    pub rest: Obj,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteRecord {
    pub record_type: String,
    pub external_id: String,
    #[serde(default)]
    pub mutation_context: Option<Js>,
}

/// A write's answer: the record as it now stands, which a movement reads.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Written {
    #[serde(flatten)]
    pub record: RecordRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<Js>>,
}

/// An update's answer; `None` from [`Adapter::update_record`] says the record is gone.
#[derive(Debug, Clone)]
pub struct Updated {
    pub written: Written,
    /// What became of the `parentLinks`: `made`, `already`, `unsupported`
    /// (an existing record cannot be attached along that edge) or `none`.
    pub association: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Deleted {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<Js>>,
}

pub trait Adapter {
    fn manifest(&self) -> AdapterManifest;

    /// The types a movement can start from.
    fn list_entry_points(&self, ctx: &Ctx) -> impl Future<Output = Answer<Vec<EntryPoint>>>;

    /// One type, or `None` when unknown.
    fn describe(&self, ctx: &Ctx, request: Describe) -> impl Future<Output = Answer<Option<TypeDescriptor>>>;

    /// Whether a record about to be written already exists: none by default,
    /// so the host creates.
    fn resolve_entity(&self, _ctx: &Ctx, _request: ResolveEntity) -> impl Future<Output = Answer<Candidates>> {
        async { Ok(Candidates::default()) }
    }

    /// A field's value: by default, read off the data the position carries.
    fn get_field_value(&self, _ctx: &Ctx, request: GetFieldValue) -> impl Future<Output = Answer<Js>> {
        async move { Ok(request.position.field(&request.field_id).cloned().unwrap_or(Js::Null)) }
    }

    fn get_related(&self, _ctx: &Ctx, _request: GetRelated) -> impl Future<Output = Answer<Vec<Related>>> {
        async { Ok(Vec::new()) }
    }

    fn create_record(&self, _ctx: &Ctx, request: CreateRecord) -> impl Future<Output = Answer<Written>> {
        async move { Err(ModuleError::adapter(format!("{} records are not written here", request.record_type)).retryable(false)) }
    }

    fn update_record(&self, _ctx: &Ctx, request: UpdateRecord) -> impl Future<Output = Answer<Option<Updated>>> {
        async move { Err(ModuleError::adapter(format!("{} records are not written here", request.record_type)).retryable(false)) }
    }

    fn delete_record(&self, _ctx: &Ctx, request: DeleteRecord) -> impl Future<Output = Answer<Deleted>> {
        async move { Err(ModuleError::adapter(format!("{} records are not deleted here", request.record_type)).retryable(false)) }
    }

    /// An optional method the manifest declares, its params and result as
    /// the protocol spells them.
    fn optional(&self, _ctx: &Ctx, method: &str, _params: Js) -> impl Future<Output = Answer<Js>> {
        let refused = ModuleError::not_implemented(method);
        async move { Err(refused) }
    }
}

/// An adapter as the host serves it.
pub struct AdapterModule<A> {
    adapter: A,
    manifest: AdapterManifest,
}

impl<A: Adapter> AdapterModule<A> {
    pub fn new(adapter: A) -> AdapterModule<A> {
        let manifest = adapter.manifest();
        AdapterModule { adapter, manifest }
    }

    async fn answer(&self, ctx: &Ctx, method: &str, params: Js) -> Answer<Js> {
        let a = &self.adapter;
        let raw = match method {
            "listEntryPoints" => to_js(&a.list_entry_points(ctx).await?)?,
            "describe" => to_js(&a.describe(ctx, from_js(method, &params)?).await?)?,
            "resolveEntity" => to_js(&a.resolve_entity(ctx, from_js(method, &params)?).await?)?,
            "getFieldValue" => a.get_field_value(ctx, from_js(method, &params)?).await?,
            "getRelated" => to_js(&a.get_related(ctx, from_js(method, &params)?).await?)?,
            "createRecord" => to_js(&a.create_record(ctx, from_js(method, &params)?).await?)?,
            "updateRecord" => match a.update_record(ctx, from_js(method, &params)?).await? {
                Some(Updated { written, association }) => {
                    let mut record = to_js(&written)?;
                    if let (Js::Obj(map), Some(association)) = (&mut record, association) {
                        map.insert("association".into(), Js::str(association));
                    }
                    record
                }
                None => Js::Obj(module_wire::obj! { "notFound" => Js::Bool(true) }),
            },
            "deleteRecord" => to_js(&a.delete_record(ctx, from_js(method, &params)?).await?)?,
            optional if self.manifest.optional_methods.iter().any(|m| m == optional) => a.optional(ctx, optional, params).await?,
            unknown => return Err(ModuleError::not_implemented(unknown)),
        };
        // The host checks every answer against the method's schema; a module
        // finds out here, by name, rather than as the host's shape error.
        module_wire::results::check(method, &self.manifest.adapter_type, &raw)
            .map_err(|refused| ModuleError::adapter(format!("this module's answer is not the protocol's: {refused}")).retryable(false))?;
        Ok(raw)
    }
}

impl<A: Adapter> Module for AdapterModule<A> {
    fn manifest(&self) -> Js {
        let m = &self.manifest;
        let methods: Vec<String> = REQUIRED_METHODS.iter().map(|s| s.to_string()).chain(m.optional_methods.iter().cloned()).collect();
        manifest_frame("adapter", &m.adapter_type, &m.supported_triggers, &methods, &m.declarations)
    }

    fn call<'a>(&'a self, ctx: &'a Ctx, method: &'a str, params: Js) -> LocalFuture<'a, Answer<Js>> {
        Box::pin(self.answer(ctx, method, params))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(cardinality: &str) -> Reference {
        Reference {
            field_id: "owner".into(),
            name: "Owner".into(),
            target_type_id: "user".into(),
            cardinality: cardinality.into(),
            direction: "outgoing".into(),
            writable: false,
            rest: Obj::new(),
        }
    }

    #[test]
    fn an_entry_point_says_how_many_records_it_holds_on_the_wire() {
        let entry = || EntryPoint { type_id: "Thing".into(), display_name: "Thing".into(), writable: false, readable: true, description: None, rest: Obj::new() };
        assert_eq!(serde_json::to_value(entry().expected_records(40)).unwrap()["expectedRecords"], 40);
        assert!(serde_json::to_value(entry()).unwrap().get("expectedRecords").is_none());
    }

    #[test]
    fn a_reference_says_it_is_never_empty_on_the_wire() {
        let json = serde_json::to_value(owner("one").never_empty()).unwrap();
        assert_eq!(json["neverEmpty"], true);
        assert_eq!(json["cardinality"], "one");
        assert!(serde_json::to_value(owner("one")).unwrap().get("neverEmpty").is_none());
    }

    #[test]
    fn a_related_record_comes_with_the_named_fields_its_data_holds() {
        let request = |fields: &[&str]| -> GetRelated {
            serde_json::from_value(serde_json::json!({
                "position": { "recordType": null, "identity": { "kind": "unstable", "data": null } },
                "fieldId": "Channels",
                "fields": fields,
                "limit": 5,
            }))
            .unwrap()
        };
        let channel = || Position::stable("chat", "Channel", "C1", module_wire::obj! { "Name" => Js::str("alerts"), "Topic" => Js::str("pages") });
        let asked = request(&["Name", "Purpose"]);
        assert!(asked.hints.get("limit").is_some() && asked.hints.get("fields").is_none(), "the other hints stay hints: {:?}", asked.hints);
        let json = serde_json::to_value(asked.related(channel())).unwrap();
        assert_eq!(json["fields"], serde_json::json!({ "Name": "alerts", "Purpose": null }), "a field the data does not hold is empty, as the default reader answers");
        assert!(serde_json::to_value(request(&[]).related(channel())).unwrap().get("fields").is_none());
        assert!(serde_json::to_value(Related::new(channel())).unwrap().get("fields").is_none());
    }

    #[test]
    fn a_type_declares_its_refusals() {
        let descriptor = TypeDescriptor {
            type_id: "Note".into(),
            display_name: "Note".into(),
            fields: Vec::new(),
            references: Vec::new(),
            deletable: None,
            rest: Obj::new(),
        };
        let bare = serde_json::to_value(&descriptor).unwrap();
        assert!(bare.get("refusals").is_none());
        let json = serde_json::to_value(
            descriptor
                .refuses(Refusal::new("LegalHold", "The record is under legal hold").field("caseId", RefusalFieldKind::String).list_field("heldUntil", RefusalFieldKind::Date))
                .refuses(Refusal::new("Locked", "Someone has it open")),
        )
        .unwrap();
        assert_eq!(
            json["refusals"],
            serde_json::json!([
                {
                    "kind": "LegalHold",
                    "description": "The record is under legal hold",
                    "fields": { "caseId": { "kind": "string" }, "heldUntil": { "kind": "date", "cardinality": "many" } }
                },
                { "kind": "Locked", "description": "Someone has it open", "fields": {} }
            ])
        );
    }
}
