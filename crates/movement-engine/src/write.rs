//! The `write` statement: run.ts's `executeWrite` for the targets this
//! engine runs — a collection of a constructed instance (`write crm-[:companies]->`),
//! an edge off a write's handle or off the event (`write co-[:notes]->`,
//! `write msg-[:replies]->`), and a held record updated in place
//! (`write co { … }`) — with the same adapter calls in the same order:
//!
//! 1. the target adapter resolved (`role: 'target'`, once per instance; a
//!    rehearsal asks the host to wrap it, and the host's wrapper captures);
//! 2. `describe`, then each field evaluated in the author's order (a spread
//!    is the field lines the checker stamped on it), cardinality-coerced;
//! 3. identity: `unique by` ∪ the descriptor's native constraints, the
//!    search record, the identity lock, `resolveEntity`, the rules, and the
//!    judge (`llm.arbitrateEntities`) when the rules cannot say;
//! 4. an update by id (its record lock, `readRecord`, the `?:` / `+:` /
//!    `+?:` merges, no-op suppression) or a create (the required-field gate);
//! 5. the firing record: per-field provenance summarised, the write's origin
//!    interned, the handle bound.

use std::rc::Rc;

use movement_checker::types::position::TypeName;
use movement_parser::ast::{self, FieldWriteMode, PathRoot, RefusalHandler, WriteExpression, WriteTarget};
use movement_parser::catalog::types::{Composite, FieldType, InstanceSchema, RefusalSchema};
use movement_parser::lowering::expression::{Expression, TraversalStep};
use serde_json::Value as Json;

use crate::bindings::{Binding, Handle, InstanceBinding, Old, Scope};
use crate::env::{self, Trail};
use crate::eval::{EvalError, Evaluated, Prov};
use crate::executor::HostError;
use crate::host::{self, Instance, ResolveAdapter, Role};
use crate::js::{self, Js, JsObject};
use crate::program::Stamp;
use crate::flow::{LockMode, LockRequest};
use crate::run::{Failure, Run, Stop};
use crate::trace::{TraceEntry, WriteOutcome, WrittenInto};
use crate::unique::{self, Key};

/// A system's refusal of a write: the module answered the store call that
/// creates or updates the record with `write_not_applied` and a kind. Only
/// a write with a handler looks inside; anywhere else it is `host`, the
/// failure it arrived as.
#[derive(Debug, Clone)]
pub(crate) struct Refusal {
    pub(crate) kind: String,
    /// The module's sentence.
    pub(crate) message: String,
    /// What the module sent of the kind, unchecked: the engine trusts it.
    pub(crate) fields: serde_json::Map<String, Json>,
    /// The module that refused (its adapter type).
    pub(crate) module: String,
    pub(crate) record_type: String,
    /// The kinds the catalog declares for `record_type`: none without a schema.
    pub(crate) declared: Vec<RefusalSchema>,
    pub(crate) host: HostError,
}

impl Refusal {
    /// `failure` as a refusal, when it is a host failure of the store call
    /// writing `target` that carries `write_not_applied` and a kind.
    fn of(failure: Failure, target: &Target) -> Result<Refusal, Failure> {
        let Failure::Host(host) = failure else { return Err(failure) };
        let detail = host.detail.get("detail");
        let code = detail.and_then(|detail| detail.get("code")).and_then(Json::as_str);
        let refusal = detail.and_then(|detail| detail.get("refusal"));
        let kind = refusal.and_then(|refusal| refusal.get("kind")).and_then(Json::as_str).filter(|kind| !kind.is_empty());
        let (Some("write_not_applied"), Some(kind)) = (code, kind) else { return Err(Failure::Host(host)) };
        let schema = target.graph.as_ref().and_then(|graph| graph.schema.as_ref());
        let record_type = crate::stamp::stamp_key(schema, &target.record_type)?;
        let declared = schema.and_then(|schema| schema.refusals.as_ref()?.get(&record_type).cloned()).unwrap_or_default();
        Ok(Refusal {
            kind: kind.to_string(),
            message: refusal.and_then(|refusal| refusal.get("message")).and_then(Json::as_str).unwrap_or(host.message()).to_string(),
            fields: refusal.and_then(|refusal| refusal.get("fields")).and_then(Json::as_object).cloned().unwrap_or_default(),
            module: target.adapter.adapter_type.clone(),
            record_type: target.record_type.clone(),
            declared,
            host,
        })
    }

    /// `failure` of the store call writing `target`, a refusal where it is one.
    fn or_failure(failure: Failure, target: &Target) -> Failure {
        Refusal::of(failure, target).map_or_else(|failure| failure, |refusal| Failure::Refused(Box::new(refusal)))
    }

    fn is_declared(&self) -> bool {
        self.declared.iter().any(|declared| declared.kind == self.kind)
    }

    /// A handled kind the record type does not declare fails the run.
    fn undeclared(&self) -> Failure {
        Failure::Undeclared(Box::new(self.clone()))
    }

    pub(crate) fn undeclared_message(&self) -> String {
        let Refusal { module, record_type, kind, .. } = self;
        format!("module `{module}` refused a write of `{record_type}` as `{kind}`, which `{record_type}` does not declare")
    }

    /// What the handler's name holds: `Kind`, `Message`, then each field
    /// the refused kind declares, in its order (the checker types `why` as
    /// one record per declared kind). A field the module did not send is
    /// null; a list field, the empty list. A field it sent that the kind
    /// does not declare is not passed on.
    pub(crate) fn why(&self) -> Js {
        let mut why = JsObject::new();
        why.set("Kind".into(), Js::str(self.kind.clone()));
        why.set("Message".into(), Js::str(self.message.clone()));
        let own = self.declared.iter().find(|declared| declared.kind == self.kind);
        for (field, ty) in own.into_iter().flat_map(|declared| declared.fields.iter()) {
            let value = match self.fields.get(field) {
                Some(sent) if !sent.is_null() => env::js_of_json(sent),
                _ if is_list_type(ty) => Js::array(Vec::new()),
                _ => Js::Null,
            };
            why.set(field.clone(), value);
        }
        Js::object(why)
    }
}

/// What a write's refusal would meet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Waiting {
    Nothing,
    Handler,
}

/// How a write with a handler ended: it wrote (its name, if any, bound),
/// or its system refused it with a declared kind, for `handler` to take.
pub(crate) enum WriteEnd<'w> {
    Wrote,
    Refused(Box<Refusal>, &'w RefusalHandler),
}

/// A write's firing record (expression.ts `WriteRecord`), held as the very
/// object the TypeScript builds: its keys in the TypeScript's order, so the
/// result, a handle read and a park all see one value.
#[derive(Debug, Clone)]
pub struct WriteRecord {
    pub object: Js,
}

impl WriteRecord {
    pub fn get(&self, key: &str) -> Js {
        unique::get(&self.object, key)
    }

    /// `readHandleField`: the specials, then what was written, then the
    /// adapter's result data, then the record as the write found it
    /// (`foundData`, version 4 on), else null.
    pub fn field(&self, field: &str) -> Result<Js, EvalError> {
        match field {
            "externalId" => return Ok(nullish_to_null(self.get("externalId"))),
            "created" => return Ok(self.get("created")),
            "committed" => return Ok(self.get("committed")),
            _ => {}
        }
        if let Js::Object(written) = self.get("writtenValues")
            && written.get(field).is_some()
        {
            return Ok(nullish_to_null(crate::js::object_property(&written, field)));
        }
        // `field in resultData` the same; past it, `foundData?.[field]`.
        if let Js::Object(data) = self.get("resultData")
            && (data.get(field).is_some() || matches!(self.get("foundData"), Js::Undefined))
        {
            return Ok(nullish_to_null(crate::js::object_property(&data, field)));
        }
        Ok(match self.get("foundData") {
            Js::Object(found) => nullish_to_null(crate::js::object_property(&found, field)),
            _ => Js::Null,
        })
    }
}

fn nullish_to_null(value: Js) -> Js {
    if value.is_nullish() { Js::Null } else { value }
}

/// A write's answer and the record it names, for the warnings it may carry.
pub(crate) struct WriteWarned<'a> {
    pub(crate) adapter: &'a TargetAdapter,
    pub(crate) record_type: &'a str,
    pub(crate) external_id: &'a Js,
    pub(crate) answer: &'a Js,
}

/// A write's firing record, and the record as it stood before the write
/// (`WriteRecord.old`, version 4 on): a snapshot of what an update found.
/// The warnings its answer carried travel with it, to be traced where the
/// write's own entry is.
pub(crate) struct Written {
    pub(crate) record: Js,
    pub(crate) before: Option<Rc<Handle>>,
    pub(crate) warnings: Vec<TraceEntry>,
}

impl Written {
    pub(crate) fn plain(record: Js) -> Written {
        Written { record, before: None, warnings: Vec::new() }
    }
}

/// What a write hands back: the binding, and the warnings its answer
/// carried, still to be traced after the write's entry.
pub(crate) struct Bound {
    pub(crate) binding: Binding,
    pub(crate) warnings: Vec<TraceEntry>,
}

impl Bound {
    pub(crate) fn unwarned(binding: Binding) -> Bound {
        Bound { binding, warnings: Vec::new() }
    }
}

/// Where a write's firing record lands (`recordWrite`'s input beside the
/// record): the name it binds, the scope it binds in, its destination, each
/// written field's trail, and the handle it moves on in place, if any.
pub(crate) struct Recorded<'r> {
    pub(crate) binding_name: Option<&'r str>,
    pub(crate) scope: &'r Scope,
    pub(crate) target: &'r Target,
    pub(crate) provenance: &'r [(String, Option<Trail>)],
    pub(crate) into: Option<&'r Rc<Handle>>,
}

/// What the engine held of a record before a write updated it (an identity
/// candidate's fields, a landing's fetched data, a handle's values) and the
/// binding a handle on it stands on (run.ts `PriorRecord`). Overlaid with
/// the read the merge makes anyway, it is the record as it stood, at no
/// extra adapter call.
pub(crate) struct Prior {
    pub(crate) data: JsObject,
    pub(crate) target_type: String,
    pub(crate) graph: Rc<InstanceBinding>,
}

/// A target adapter: its `adapterType`, whether writes through it are
/// rehearsed (captured, not committed), and what answers its calls.
#[derive(Debug)]
pub struct TargetAdapter {
    pub adapter_type: String,
    pub dry: bool,
    pub through: Through,
}

/// The functions a destination field advertises (`bindMovementFieldFunctions`),
/// bound to the write's target: called by their lowered names.
pub(crate) struct FieldFunctions {
    adapter_type: String,
    instance: Option<Instance>,
    record_type: String,
    field_id: String,
    /// Each lowered name with the name the field advertises it under; a
    /// later one of the same lowered name wins, as the map's assignment does.
    names: Vec<(String, String)>,
}

impl FieldFunctions {
    /// None when the field advertises none.
    fn of(field: Option<&Js>, adapter: &TargetAdapter, record_type: &str, field_id: &str) -> Option<FieldFunctions> {
        let Js::Array(functions) = unique::get(field?, "functions") else { return None };
        let mut names: Vec<(String, String)> = Vec::new();
        for function in functions.items().iter() {
            let name = unique::get(function, "name").to_js_string();
            let lowered = movement_parser::lowering::field_function_id(&name);
            names.retain(|(l, _)| *l != lowered);
            names.push((lowered, name));
        }
        if names.is_empty() {
            return None;
        }
        let instance = match &adapter.through {
            Through::Host(instance) => Some(instance.clone()),
            Through::Local(_) => None,
        };
        Some(FieldFunctions { adapter_type: adapter.adapter_type.clone(), instance, record_type: record_type.to_string(), field_id: field_id.to_string(), names })
    }

    pub(crate) fn has(&self, id: &str) -> bool {
        self.names.iter().any(|(lowered, _)| lowered == id)
    }
}

impl Run<'_> {
    /// `invokeFieldFunction`: `args[0]` as the brief, the rest as data.
    pub(crate) async fn field_function(&self, field: &FieldFunctions, id: &str, args: &[Js]) -> Result<Result<Js, EvalError>, Failure> {
        let name = field.names.iter().find(|(lowered, _)| lowered == id).map(|(_, name)| name.clone()).unwrap_or_default();
        let Some(instance) = field.instance.as_ref().filter(|instance| instance.has("invokeFieldFunction")) else {
            return Ok(Err(EvalError::engine(
                "MOVENG_RUNTIME",
                format!("the '{}' adapter advertises {name}() on '{}.{}' but does not implement invokeFieldFunction", field.adapter_type, field.record_type, field.field_id),
            )));
        };
        let brief = match args.first() {
            None | Some(Js::Undefined | Js::Null) => String::new(),
            Some(value) => value.to_js_string(),
        };
        let data = Js::array(args.iter().skip(1).cloned().collect());
        let call = env::object_of(vec![
            ("recordType", Js::str(field.record_type.clone())),
            ("fieldId", Js::str(field.field_id.clone())),
            ("functionName", Js::str(name)),
            ("args", env::object_of(vec![("instructions", Js::str(brief)), ("data", data)])),
        ]);
        match self.call_adapter(instance, "invokeFieldFunction", call).await {
            Ok(value) => Ok(Ok(value)),
            Err(Failure::Host(error)) => Err(Failure::Host(error)),
            Err(other) => Err(other),
        }
    }
}

/// Who answers a target adapter's calls: the host, for the instance it
/// resolved; or this engine, for an edge of a node the run built.
#[derive(Debug)]
pub enum Through {
    Host(Instance),
    Local(Rc<crate::local::LocalEdge>),
}

impl TargetAdapter {
    /// The store over a run-built node's edge (`localEdgeAdapter`).
    pub fn local(edge: crate::local::LocalEdge) -> TargetAdapter {
        TargetAdapter { adapter_type: crate::local::LOCAL_ADAPTER_TYPE.into(), dry: false, through: Through::Local(Rc::new(edge)) }
    }

    /// Whether the adapter implements `method`.
    pub fn has(&self, method: &str) -> bool {
        match &self.through {
            Through::Host(instance) => instance.has(method),
            Through::Local(_) => matches!(
                method,
                "listEntryPoints" | "describe" | "resolveEntity" | "createRecord" | "updateRecord" | "readRecord" | "deleteRecord" | "getFieldValue" | "getRelated"
            ),
        }
    }

    pub fn local_edge(&self) -> Option<&Rc<crate::local::LocalEdge>> {
        match &self.through {
            Through::Local(edge) => Some(edge),
            Through::Host(_) => None,
        }
    }
}

/// One parent a linked write hangs off (`ResolvedWriteTarget.parents[n]`).
pub(crate) struct Parent {
    handle_name: String,
    edge_name: String,
    record_type: String,
    external_id: Js,
    data: Option<Js>,
}

/// One path's parent (`resolveLinkedParent`'s answer).
struct LinkedParent {
    graph: Rc<InstanceBinding>,
    record_type: String,
    root_name: String,
    parent: Parent,
    where_: Option<TargetWhere>,
}

/// `ResolvedWriteTarget`.
pub(crate) struct Target {
    pub(crate) adapter: Rc<TargetAdapter>,
    pub(crate) record_type: String,
    /// The system the record lives in; none for an edge of a node the run
    /// built, which has no system behind it (`WriteDestination`).
    pub(crate) graph: Option<Rc<InstanceBinding>>,
    pub(crate) parents: Vec<Parent>,
    pub(crate) handle_type: Option<String>,
    /// The target edge's WHERE, when it carries one.
    pub(crate) where_: Vec<TargetWhere>,
}

impl Target {
    /// A target with no parents and no WHERE: what a criteria link searches.
    /// An edge of a node the run built: its store, the edge's name as the
    /// written type, no system, no parents (`WriteDestination`).
    pub(crate) fn local(adapter: Rc<TargetAdapter>, edge: &str) -> Target {
        Target { adapter, record_type: edge.to_string(), graph: None, parents: Vec::new(), handle_type: None, where_: Vec::new() }
    }

    pub(crate) fn bare(adapter: Rc<TargetAdapter>, record_type: String, graph: Rc<InstanceBinding>) -> Target {
        Target { adapter, record_type, graph: Some(graph), parents: Vec::new(), handle_type: None, where_: Vec::new() }
    }
}

/// `resolvePositionWriteTarget`'s answer: the update's destination, the
/// system the record is in (always one: a position write names a record a
/// system holds), and the record's id.
pub(crate) struct PositionTarget {
    pub(crate) target: Target,
    pub(crate) graph: Rc<InstanceBinding>,
    pub(crate) external_id: Js,
}

/// Which statement takes a record in hand (`position_target_of`): its
/// refusals name the statement as written.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordUse<'a> {
    /// `write x { … }`.
    Update,
    /// `delete x`.
    Delete,
    /// One end of a `link` or an `unlink`, the statement as written.
    LinkEnd(&'a str),
}

impl RecordUse<'_> {
    fn verb(self) -> &'static str {
        match self {
            RecordUse::Update => "update",
            RecordUse::Delete => "delete",
            RecordUse::LinkEnd(_) => "link",
        }
    }

    fn statement(self, alias: &str) -> String {
        match self {
            RecordUse::Update => format!("write {alias} {{ … }}"),
            RecordUse::Delete => format!("delete {alias}"),
            RecordUse::LinkEnd(at) => at.to_string(),
        }
    }
}

/// Which statement a target is resolved for: its messages name it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verb {
    Write,
    Match,
}

/// What `evaluateWriteFields` hands back.
pub(crate) struct Fields {
    pub(crate) fields: Js,
    pub(crate) provenance: Vec<(String, Option<Trail>)>,
    semantics: Vec<(String, FieldWriteMode)>,
    pub(crate) descriptor: Js,
    /// Per field, the citation an untransformed extracted value earns
    /// (`fieldEvidenceFromProvenance`).
    evidence: Vec<(String, Js)>,
    /// The source content of every extracted record a field reads
    /// (`collectWriteResources`), once each by id.
    resources: Vec<Js>,
}

impl Fields {
    /// `evidenceForWrite`: the citations of the fields written, none when
    /// none has one.
    fn evidence_for(&self, written: &Js) -> Js {
        let Js::Object(written) = written else { return Js::Undefined };
        let mut evidence = JsObject::new();
        for (field, _) in written.entries() {
            if let Some((_, cited)) = self.evidence.iter().find(|(name, _)| name == field) {
                evidence.set(field.clone(), cited.clone());
            }
        }
        if evidence.entries().is_empty() { Js::Undefined } else { Js::object(evidence) }
    }
}

/// One field line, a spread's included: its name, its value's text, the
/// span its literals cite and its write mode.
pub(crate) struct Line {
    name: String,
    slot: ast::ExprSlot,
    semantics: Option<FieldWriteMode>,
    /// The value the check settled for the line instead of its text: the
    /// fields of the node it names as an answer's shape (`nodeSchema`).
    settled: Option<Js>,
}

impl Line {
    /// A field line as written (a match's, which has no spreads).
    pub(crate) fn of(field: &ast::FieldEntry) -> Line {
        Line { name: field.name.clone(), slot: field.value.clone(), semantics: field.semantics, settled: None }
    }
}

/// The graph the run built that a write to `target` would go into, as the
/// program names it: the plain name its path starts from, bound to a node
/// the run built, and the edges it walks (none for a landing written in
/// place). None for a path rooted in an expression (`m.k-[:x]->`): the
/// trace names no graph it would have to guess at.
fn built_graph_written(target: &WriteTarget, scope: &Rc<Scope>) -> Option<WrittenInto> {
    let (name, path) = match target {
        WriteTarget::Linked { path: head, .. } => {
            let Some(PathRoot::Name { name }) = &head.root else { return None };
            let EdgeShape::One { edge, .. } = edge_shape(head) else { return None };
            (name, vec![edge])
        }
        WriteTarget::Position { root: PathRoot::Name { name }, .. } => (name, Vec::new()),
        WriteTarget::Position { root: PathRoot::Expression { .. }, .. } | WriteTarget::Tuple { .. } => return None,
    };
    matches!(scope.resolve(name), Some(Binding::Node(_))).then(|| WrittenInto { name: name.clone(), path })
}

/// `memberPathBindingName`: the name a member path (`m.k`, ``m.`a b`.c``)
/// written as a target's root is bound to for the write alone.
pub(crate) fn member_path_binding_name(expr: &ast::ExprSlot) -> Option<String> {
    let raw = crate::js::trim(&expr.raw);
    let units: Vec<u16> = movement_parser::util::form::units_vec(raw);
    let (names, end) = movement_parser::scan::scan_member_path(&units, 0)?;
    (end == units.len()).then(|| names.join("."))
}

impl Run<'_> {
    /// `bindTargetRoots`: a target whose root is a member path, with each
    /// such root bound (`bindSlotValue`) to a name of its own in a scope
    /// over `scope`, and the target reading those names; `None` when every
    /// root is a name already.
    pub(crate) async fn bound_target_roots(&self, target: &WriteTarget, scope: &Rc<Scope>) -> Result<Option<(WriteTarget, Rc<Scope>)>, Stop> {
        let mut bound: Vec<(String, ast::ExprSlot)> = Vec::new();
        let mut name_of = |root: &PathRoot| -> Result<PathRoot, Stop> {
            let PathRoot::Expression { expr } = root else { return Ok(root.clone()) };
            let name = member_path_binding_name(expr).ok_or_else(|| {
                thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!("'{}' starts a write — only a name or a member path can, and the parser should have refused it", expr.raw),
                ))
            })?;
            bound.push((name.clone(), expr.clone()));
            Ok(PathRoot::Name { name })
        };
        let mut head = |path: &ast::PathHead| -> Result<ast::PathHead, Stop> {
            let mut path = path.clone();
            if let Some(root) = &path.root {
                path.root = Some(name_of(root)?);
            }
            Ok(path)
        };
        let named = match target {
            WriteTarget::Linked { path, explicit_type, span } => WriteTarget::Linked { path: head(path)?, explicit_type: explicit_type.clone(), span: *span },
            WriteTarget::Tuple { paths, explicit_type, span } => {
                WriteTarget::Tuple { paths: paths.iter().map(&mut head).collect::<Result<_, _>>()?, explicit_type: explicit_type.clone(), span: *span }
            }
            WriteTarget::Position { root, span } => WriteTarget::Position { root: name_of(root)?, span: *span },
        };
        if bound.is_empty() {
            return Ok(None);
        }
        let own = scope.child();
        for (name, expr) in &bound {
            let binding = self.bind_slot_binding(expr, scope).await?;
            own.declare(name.clone(), binding);
        }
        Ok(Some((named, own)))
    }

    /// `executeWrite`. `path` is the write expression's AST path, where the
    /// checker's spread stamps are keyed.
    /// What it hands back is what a write argument passes on: the handle, or
    /// the landing a write into a run-built node's edge made or merged into.
    /// Traced as one `write` entry where the recording option asks.
    pub(crate) async fn write(&self, write: &WriteExpression, binding_name: Option<&str>, scope: &Rc<Scope>, path: &str) -> Result<Binding, Stop> {
        self.write_judged(write, binding_name, scope, path, Waiting::Nothing).await
    }

    /// `write`, where its handler takes a refusal of a kind the record type
    /// declares. It hands the refusal back rather than running the handler:
    /// the write's locks are let go by then, so the handler may write the
    /// same record again. A write with no handler is `write`.
    pub(crate) async fn write_handled<'w>(&self, write: &'w WriteExpression, binding_name: Option<&str>, scope: &Rc<Scope>, path: &str) -> Result<WriteEnd<'w>, Stop> {
        match (self.write_judged(write, binding_name, scope, path, if write.refused.is_some() { Waiting::Handler } else { Waiting::Nothing }).await, &write.refused) {
            (Ok(_), _) => Ok(WriteEnd::Wrote),
            (Err(Stop::Thrown(Failure::Refused(refusal))), Some(handler)) => Ok(WriteEnd::Refused(refusal, handler)),
            (Err(stop), _) => Err(stop),
        }
    }

    /// `write`, as `waiting` says. Only a handler's wait judges a refusal's
    /// kind (one the record type does not declare fails the run), and a
    /// handled refusal is traced whatever the recording option, within the
    /// iterations a fan-out records.
    async fn write_judged(&self, write: &WriteExpression, binding_name: Option<&str>, scope: &Rc<Scope>, path: &str, waiting: Waiting) -> Result<Binding, Stop> {
        let before = self.writes.borrow().len();
        // Read before the write runs: a write can bind the name it starts from.
        let into = if self.recorder.adds_kinds() { built_graph_written(&write.target, scope) } else { None };
        let (mut written, warnings) = match self.write_unrecorded(write, binding_name, scope, path).await {
            Ok(Bound { binding, warnings }) => (Ok(binding), warnings),
            Err(stop) => (Err(stop), Vec::new()),
        };
        let mut refused = None;
        if waiting == Waiting::Handler && let Err(Stop::Thrown(Failure::Refused(refusal))) = &written {
            if refusal.is_declared() {
                refused = Some(refusal.kind.clone());
            } else {
                written = Err(Stop::Thrown(refusal.undeclared()));
            }
        }
        if matches!(written, Ok(_) | Err(Stop::Thrown(_))) {
            let entry = |recorder: &crate::recording::Recorder| {
                let (record, index) = {
                    let writes = self.writes.borrow();
                    if writes.len() > before { (writes.last().cloned(), Some(writes.len() - 1)) } else { (None, None) }
                };
                let outcome = match (&written, &record) {
                    (Err(_), _) => WriteOutcome::Failed,
                    (Ok(_), Some(record)) if matches!(record.get("committed"), Js::Bool(true)) => WriteOutcome::Landed,
                    (Ok(_), _) => WriteOutcome::NotLanded,
                };
                // Only a record the run's own graph took: a write through a
                // built node's edge onto a reference reached a system.
                let into = into.filter(|_| record.as_ref().is_some_and(|record| matches!(record.get("local"), Js::Object(_))));
                let modes = write
                    .fields
                    .iter()
                    .filter_map(|field| Some((field.name.clone(), field.semantics?)))
                    .chain(write.spreads.iter().flatten().filter_map(|spread| Some((spread.source.clone(), spread.semantics?))))
                    .collect();
                let values = recorder.admitted(record.as_ref().filter(|_| written.is_ok()).and_then(|record| recorder.plain(&record.get("writtenValues"))));
                let error = match &written {
                    Err(Stop::Thrown(failure)) => recorder.admitted(recorder.plain(&Js::str(crate::run::failure_parts(failure).1))),
                    _ => None,
                };
                TraceEntry::Write { outcome, refused: refused.clone(), index, into, modes, values, error }
            };
            if refused.is_some() {
                if self.within_recorded_iterations() {
                    self.trace(entry(&self.recorder));
                }
            } else {
                self.record_with(entry);
            }
        }
        for warning in warnings {
            self.trace(warning);
        }
        written
    }

    async fn write_unrecorded(&self, write: &WriteExpression, binding_name: Option<&str>, scope: &Rc<Scope>, path: &str) -> Result<Bound, Stop> {
        if let Some((target, own)) = self.bound_target_roots(&write.target, scope).await? {
            let rooted = WriteExpression { target, ..write.clone() };
            let written = Box::pin(self.write_unrecorded(&rooted, binding_name, &own, path)).await?;
            if let Some(name) = binding_name {
                scope.declare(name, written.binding.clone());
            }
            return Ok(written);
        }
        let lines = self.write_lines(write, path)?;
        // Against a declared shape: an in-memory position of its type.
        if let WriteTarget::Linked { path, .. } = &write.target
            && let Some(PathRoot::Name { name }) = &path.root
            && let Some(Binding::Shape(shape)) = scope.resolve(name)
        {
            return self.shape_write(write, &lines, path, &shape, binding_name, scope).await.map(Bound::unwarned);
        }
        // Into an edge of a node this run built: the engine is the adapter.
        if let WriteTarget::Linked { path, .. } = &write.target
            && let Some(PathRoot::Name { name }) = &path.root
            && let Some(Binding::Node(node)) = scope.resolve(name)
        {
            return self.local_write(write, &lines, path, node, binding_name, scope).await;
        }
        // The checker refuses `bind` whole (MOV_WRITE_BIND_RETIRED).
        assert!(write.bind.is_none(), "the checker refuses a bound write");
        match &write.target {
            WriteTarget::Position { root: PathRoot::Name { name }, .. } => {
                if let Some(Binding::Node(landing)) = scope.resolve(name) {
                    return self.local_position_write(name, &lines, landing, binding_name, scope).await;
                }
                return self.position_write(name, &lines, binding_name, scope).await;
            }
            // The parser refuses a write from anything but a name.
            WriteTarget::Position { root: PathRoot::Expression { .. }, .. } => unreachable!("the parser refuses a write rooted in an expression"),
            WriteTarget::Linked { .. } | WriteTarget::Tuple { .. } => {}
        }
        let resolved = self.write_target(&self.checked_write_target(&write.target, path), scope, Verb::Write).await?;
        let evaluated = self.write_fields(&lines, &resolved, scope).await?;
        let handle_type = discriminated_handle_type(resolved.graph.as_ref().and_then(|g| g.schema.as_ref()), &resolved.record_type, &evaluated.fields).map_err(thrown)?;
        let target = Target { handle_type, ..resolved };
        let identity = self.unique_by_identity(&write.unique_by, &target)?;
        let native = unique::get(&evaluated.descriptor, "uniquenessConstraints");
        let constraints = unique::merge(&native, identity.branches.clone());
        let resolve_record = self.identity_record(&evaluated.fields, &identity.overlay, &constraints, &target);
        let parent_links = parent_links(&target);
        let lock_names = unique::identity_lock_requests(
            &target.adapter.adapter_type,
            &target.record_type,
            &constraints,
            &resolve_record,
            &evaluated.fields,
        );
        let mut written = self
            .with_locks(lock_names, self.find_then_write(&target, &evaluated, &resolve_record, &constraints, &identity.narrowings, &parent_links, scope))
            .await?;
        let warnings = std::mem::take(&mut written.warnings);
        let handle = self.record_write(written, Recorded { binding_name, scope, target: &target, provenance: &evaluated.provenance, into: None });
        Ok(Bound { binding: Binding::Handle(handle), warnings })
    }

    /// The write's target, naming the type it creates when the check stamped
    /// one (`writtenType`): off a record a hop's WHERE chose, the record
    /// carries only its own type, and the check typed it as the member the
    /// WHERE chose — the run creates what the check checked.
    fn checked_write_target<'t>(&self, target: &'t WriteTarget, path: &str) -> std::borrow::Cow<'t, WriteTarget> {
        match (target, self.checked.stamp(&format!("{path}/target"))) {
            (WriteTarget::Linked { path, explicit_type: None, span }, Some(Stamp::WrittenType(written))) => {
                std::borrow::Cow::Owned(WriteTarget::Linked { path: path.clone(), explicit_type: Some(written), span: *span })
            }
            _ => std::borrow::Cow::Borrowed(target),
        }
    }

    /// The write's field lines, its spreads written out (`expandWriteSpreads`)
    /// from the fields the checker stamped on each.
    fn write_lines(&self, write: &WriteExpression, path: &str) -> Result<Vec<Line>, Stop> {
        let mut lines: Vec<Line> = write
            .fields
            .iter()
            .enumerate()
            .map(|(index, f)| {
                let settled = match self.checked.stamp(&format!("{path}/fields/{index}/value")) {
                    Some(Stamp::NodeSchema(schema)) => Some(env::js_of_json(&schema)),
                    _ => None,
                };
                Line { name: f.name.clone(), slot: f.value.clone(), semantics: f.semantics, settled }
            })
            .collect();
        let spreads = write.spreads.as_deref().unwrap_or_default();
        if spreads.is_empty() {
            return Ok(lines);
        }
        let mut written: Vec<String> = lines.iter().map(|l| l.name.clone()).collect();
        let mut expanded: Vec<Line> = Vec::new();
        for (index, spread) in spreads.iter().enumerate().rev() {
            let at = format!("{path}/spreads/{index}");
            let Some(Stamp::SpreadFields(fields)) = self.checked.stamp(&at) else {
                return Err(thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!(
                        "'...{}' has no field list — the program was not checked, or the checker should have refused this spread",
                        spread.source
                    ),
                )));
            };
            let mut these = Vec::new();
            for name in &fields {
                if written.contains(name) {
                    continue;
                }
                written.push(name.clone());
                // `spreadSourceText`: a member path as written, a name spelled.
                let source = if spread.path.is_some() { spread.source.clone() } else { spell_name(&spread.source) };
                these.push(Line {
                    name: name.clone(),
                    slot: ast::ExprSlot {
                        raw: format!("{source}.{}", spell_name(name)),
                        span: spread.span,
                        eager: false,
                    },
                    semantics: spread.semantics,
                    settled: None,
                });
            }
            these.extend(expanded);
            expanded = these;
        }
        lines.extend(expanded);
        Ok(lines)
    }

    /// `resolveWriteTarget` for a linked target: a collection of an instance,
    /// or one edge off a handle, the event or a traversed record (a block's
    /// hop alias).
    pub(crate) async fn write_target(&self, target: &WriteTarget, scope: &Rc<Scope>, verb: Verb) -> Result<Target, Stop> {
        let (path, explicit_type) = match target {
            WriteTarget::Linked { path, explicit_type, .. } => (path, explicit_type),
            WriteTarget::Tuple { paths, explicit_type, .. } => return self.tuple_target(paths, explicit_type.as_deref(), scope, verb).await,
            // A write's never reaches here (`write` dispatches it first); a
            // match's fails as the TypeScript's does.
            WriteTarget::Position { root, .. } => {
                let spelled = match root {
                    PathRoot::Name { name } => spell_name(name),
                    PathRoot::Expression { expr } => expr.raw.clone(),
                };
                return Err(thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!("'write {spelled} {{ … }}' is a position write — it should have been dispatched to the update path"),
                )));
            }
        };
        let root_name = match &path.root {
            Some(PathRoot::Name { name }) => Some(name.clone()),
            _ => None,
        };
        let root = root_name.as_deref().and_then(|name| scope.resolve(name));
        if let Some(Binding::Instance(instance)) = &root {
            let (edge, where_) = self.single_edge(path, "a linked write walks exactly one declared edge from its root")?;
            let collection = instance.schema.as_ref().and_then(|schema| Some((schema, schema.collections.0.get(&edge)?)));
            // At the root the collection is the edge, landing on its target,
            // as the checker reads a root write.
            let record_type = match (explicit_type.as_deref(), collection) {
                (Some(explicit), Some((schema, collection))) => {
                    explicit_type_along(instance, Along { schema, edge: &movement_checker::types::position::edge_schema_to(&collection.target), explicit })?
                }
                (Some(explicit), None) => explicit.to_string(),
                (None, Some((_, collection))) => collection.target.clone(),
                (None, None) => edge,
            };
            let adapter = self.target_adapter(instance).await?;
            return Ok(Target { adapter, record_type, graph: Some(instance.clone()), parents: Vec::new(), handle_type: None, where_: where_.into_iter().collect() });
        }
        let parent = self.linked_parent(path, explicit_type.as_deref(), root_name.as_deref(), root, verb, false).await?;
        let adapter = self.target_adapter(&parent.graph).await?;
        Ok(Target {
            adapter,
            record_type: parent.record_type,
            graph: Some(parent.graph),
            parents: vec![parent.parent],
            handle_type: None,
            where_: parent.where_.into_iter().collect(),
        })
    }

    /// `resolveTupleWriteTarget`: one record at the convergence of every
    /// path, each resolved as a linked write's parent; all in one graph, all
    /// inferring one type, every path's WHERE a condition on the record.
    async fn tuple_target(&self, paths: &[ast::PathHead], explicit_type: Option<&str>, scope: &Rc<Scope>, verb: Verb) -> Result<Target, Stop> {
        let mut resolved = Vec::with_capacity(paths.len());
        for path in paths {
            let root_name = match &path.root {
                Some(PathRoot::Name { name }) => Some(name.clone()),
                _ => None,
            };
            let root = root_name.as_deref().and_then(|name| scope.resolve(name));
            resolved.push(self.linked_parent(path, explicit_type, root_name.as_deref(), root, verb, true).await?);
        }
        let Some((first, rest)) = resolved.split_first() else {
            return Err(thrown(Failure::engine("MOVENG_RUNTIME", "a tuple write with no paths — the checker should have caught this".into())));
        };
        for other in rest {
            if !Rc::ptr_eq(&other.graph, &first.graph) {
                return Err(thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!(
                        "a tuple write's paths must land in the same graph — '{}' is in '{}' and '{}' is in '{}'",
                        first.root_name, first.graph.name, other.root_name, other.graph.name
                    ),
                )));
            }
            if other.record_type != first.record_type {
                return Err(thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!(
                        "the tuple's paths must converge on ONE written type — '{}-[:{}]->' infers '{}' but '{}-[:{}]->' infers '{}'",
                        first.root_name, first.parent.edge_name, first.record_type, other.root_name, other.parent.edge_name, other.record_type
                    ),
                )));
            }
        }
        let graph = first.graph.clone();
        let record_type = first.record_type.clone();
        let adapter = self.target_adapter(&graph).await?;
        let mut parents = Vec::new();
        let mut where_ = Vec::new();
        for parent in resolved {
            parents.push(parent.parent);
            where_.extend(parent.where_);
        }
        Ok(Target { adapter, record_type, graph: Some(graph), parents, handle_type: None, where_ })
    }

    /// `resolveLinkedParent` (with, for a linked write, `linkedPathGraph`
    /// first): the record the path's root names parents the write, one
    /// declared edge down, in the graph it lives in.
    #[allow(clippy::too_many_arguments)]
    async fn linked_parent(
        &self,
        path: &ast::PathHead,
        explicit_type: Option<&str>,
        root_name: Option<&str>,
        root: Option<Binding>,
        verb: Verb,
        tuple: bool,
    ) -> Result<LinkedParent, Stop> {
        let name = root_name.unwrap_or_default().to_string();
        let describe = |b: &Option<Binding>| b.as_ref().map_or("not in scope".to_string(), |b| describe_binding(b).to_string());
        // `linkedPathGraph`: a linked write's graph is resolved first; a
        // tuple's after each path's own checks.
        let graph_of = |root: &Option<Binding>| -> Result<Rc<InstanceBinding>, Stop> {
            match root {
                Some(Binding::Handle(handle)) => Ok(handle.graph.clone()),
                Some(Binding::Event) => self.source_instance.borrow().clone().ok_or_else(|| thrown(self.unnamed_graph(&name))),
                Some(Binding::Landed(landed)) => Ok(landed.read.graph.clone()),
                other => Err(thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!("a linked write's path must start at a bound write handle or a traversed record — '{name}' is {}", describe(other)),
                ))),
            }
        };
        let early = if tuple { None } else { Some(graph_of(&root)?) };
        if tuple && (root_name.is_none() || !matches!(root, Some(Binding::Handle(_) | Binding::Landed(_) | Binding::Event))) {
            return Err(thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("a linked write's path must start at a bound write handle, a traversed record, or the event — '{name}' is {}", describe(&root)),
            )));
        }
        let (parent_type, parent_id, parent_data) = match &root {
            Some(Binding::Handle(handle)) => (handle.target_type.clone(), handle.record().get("externalId"), Some(handle.record().get("resultData"))),
            Some(Binding::Landed(landed)) => {
                let position = &landed.position();
                match (crate::traverse::record_type(position), crate::traverse::is_stable(position)) {
                    (Some(record_type), true) => (record_type, crate::traverse::record_id(position), Some(crate::traverse::position_data(position))),
                    _ => {
                        return Err(thrown(Failure::engine(
                            "MOVENG_RUNTIME",
                            format!(
                                "'{name}' is a traversed position without a stable record id — only positions with durable native identity (e.g. a WHERE-selected Spreadsheet or Channel) can parent a linked write"
                            ),
                        )));
                    }
                }
            }
            _ => {
                let source = self.source.borrow().clone().expect("the event is seeded before the body runs");
                let position = &source.position;
                match (&position.record_id, &position.record_type) {
                    (Some(id), Some(record_type)) => (record_type.clone(), Js::str(id.clone()), Some(position.data.clone())),
                    _ => {
                        return Err(thrown(Failure::engine(
                            "MOVENG_RUNTIME",
                            format!("'{name}' (the event) carries no durable record id — this source's events can't parent a linked write"),
                        )));
                    }
                }
            }
        };
        let (edge, where_) = self.single_edge(path, "a linked write walks exactly one declared edge from its parent handle")?;
        let graph = match early {
            Some(graph) => graph,
            None => graph_of(&root)?,
        };
        let record_type = infer_linked_type(&graph, &parent_type, &edge, explicit_type, &name, verb)?;
        let data = parent_data.filter(|d| matches!(d, Js::Object(_) | Js::Array(_)));
        Ok(LinkedParent {
            graph,
            record_type,
            root_name: name.clone(),
            parent: Parent { handle_name: name, edge_name: edge, record_type: parent_type, external_id: parent_id, data },
            where_,
        })
    }

    /// `singleWriteEdge`: the one edge step a linked path walks, and its WHERE.
    /// `materializeShapeWrite`: `write Files-[:file]-> { … }` against a
    /// shape (retired at author time, run while a saved program still holds
    /// one): no adapter, no identity, no firing record — the fields evaluate
    /// here and the result is an in-memory position of the shape's type,
    /// every field's trail intact.
    async fn shape_write(&self, write: &WriteExpression, lines: &[Line], path: &ast::PathHead, shape: &crate::bindings::ShapeBinding, binding_name: Option<&str>, scope: &Rc<Scope>) -> Result<Binding, Stop> {
        let (node, where_) = self.single_edge(path, "a linked write walks exactly one declared edge from its root")?;
        if where_.is_some() {
            return Err(thrown(Failure::unsupported("WHERE on a shape write", "a shape position is in-memory — there are no existing records to narrow")));
        }
        if !write.unique_by.is_empty() {
            return Err(thrown(Failure::unsupported("unique by on a shape write", "a shape position is in-memory — there is no store to resolve identity against")));
        }
        let mut fields = JsObject::new();
        let mut provenance = JsObject::new();
        for line in lines {
            let evaluated = self.evaluate_slot(&line.slot, scope).await?;
            if matches!(evaluated.value, Js::Undefined) {
                continue;
            }
            let trail = self.trail_or_none(&evaluated.prov, scope);
            fields.set(line.name.clone(), evaluated.value);
            provenance.set(line.name.clone(), crate::park::provenance_of(self, &trail));
        }
        let written = Binding::ShapePosition(Rc::new(crate::bindings::ShapePosition {
            shape: Js::str(shape.declared.declaration.name.clone()),
            node: Js::str(node),
            fields: Js::object(fields),
            field_provenance: Js::object(provenance),
        }));
        if let Some(name) = binding_name {
            scope.declare(name, written.clone());
        }
        Ok(written)
    }

    pub(crate) fn single_edge(&self, path: &ast::PathHead, detail: &str) -> Result<(String, Option<TargetWhere>), Stop> {
        match edge_shape(path) {
            EdgeShape::One { edge, where_ } => Ok((edge, where_)),
            EdgeShape::MultiHop => Err(thrown(Failure::unsupported("multi-hop linked writes", detail))),
            EdgeShape::Invalid(e) => {
                Err(thrown(Failure::engine("MOVENG_RUNTIME", format!("invalid block head (the checker should have caught this): {e}"))))
            }
        }
    }

    fn unnamed_graph(&self, name: &str) -> Failure {
        Failure::engine(
            "MOVENG_RUNTIME",
            format!(
                "a linked write's parent — the system '{name}' came from can't be determined, so there is no target to act on. Root the path at a NAMED system: construct one (`crm = attio(credentials: …)`) and start the traversal from that name"
            ),
        )
    }

    /// `targetAdapterFor`: one resolve per instance, rehearsed when the run
    /// or the instance's own construction says so.
    pub(crate) async fn target_adapter(&self, instance: &InstanceBinding) -> Result<Rc<TargetAdapter>, Stop> {
        let dry = self.input.dry_run
            || instance.construction_config.iter().any(|(k, v)| k == "dry_run" && js::to_lower_case(js::trim(v)) == "true");
        let credentials_id = instance.credential_name.as_deref().and_then(|name| self.credential_id(name));
        let construction_args: std::collections::BTreeMap<String, String> = instance
            .construction_config
            .iter()
            .filter(|(k, _)| k != "dry_run")
            .map(|(k, v)| (k.clone(), unquote_construction_arg(v)))
            .collect();
        let key = format!("{dry} {} {} {:?}", instance.adapter_slug, credentials_id.as_deref().unwrap_or(""), construction_args);
        if let Some((_, cached)) = self.targets.borrow().iter().find(|(k, _)| *k == key) {
            return Ok(cached.clone());
        }
        let resolved = self
            .resolve_adapter(&ResolveAdapter {
                adapter_type: instance.adapter_slug.clone(),
                credentials_id,
                construction_args: (!construction_args.is_empty()).then_some(construction_args),
                role: Role::Target,
                dry_run: dry,
            })
            .await
            .map_err(thrown)?
            .unwrap_or(Json::Null);
        let handle = host::instance_of(&resolved)
            .ok_or_else(|| thrown(Failure::engine("MOVENG_RUNTIME", format!("adapters.resolve answered {resolved}"))))?;
        let adapter_type = resolved.get("adapterType").and_then(Json::as_str).unwrap_or(&instance.adapter_slug).to_string();
        let target = Rc::new(TargetAdapter { adapter_type, dry, through: Through::Host(handle) });
        self.targets.borrow_mut().push((key, target.clone()));
        Ok(target)
    }

    /// `evaluateWriteFields`: `describe`, then each line in order.
    pub(crate) async fn write_fields(&self, lines: &[Line], target: &Target, scope: &Rc<Scope>) -> Result<Fields, Stop> {
        let (adapter, record_type) = (&*target.adapter, target.record_type.as_str());
        let schema = target.graph.as_ref().and_then(|graph| graph.schema.as_ref());
        let descriptor = self.store_call(adapter, "describe", env::object_of(vec![("typeId", Js::str(record_type))])).await.map_err(thrown)?;
        let described: Vec<Js> = match unique::get(&descriptor, "fields") {
            Js::Array(list) => list.items().clone(),
            _ => Vec::new(),
        };
        let mut fields = JsObject::new();
        let mut provenance: Vec<(String, Option<Trail>)> = Vec::new();
        let mut semantics = Vec::new();
        for line in lines {
            // `new Map(fields.map((f) => [f.displayName, f]))`: the last wins.
            let field = described.iter().rev().find(|f| matches!(unique::get(f, "displayName"), Js::String(n) if n == line.name));
            let functions = FieldFunctions::of(field, adapter, record_type, &line.name);
            if let Some(settled) = &line.settled {
                fields.set(line.name.clone(), settled.clone());
                continue;
            }
            let evaluated = match &functions {
                Some(functions) => {
                    let staged = self.staged(&line.slot, scope).await?;
                    let (slot, at) = match &staged {
                        Some((slot, scratch)) => (slot, scratch),
                        None => (&line.slot, scope),
                    };
                    let expr = crate::run::lowered(slot, |tree| movement_parser::lowering::lower_expression(tree, &slot.raw), "expression").map_err(thrown)?;
                    let span = env::js_of_json(&serde_json::to_value(line.slot.span).expect("a span is JSON"));
                    let evaluated = self.evaluate_with(&expr, at, Some(span), None, Some(functions)).await?;
                    out_of(evaluated, at)
                }
                None => self.evaluate_slot(&line.slot, scope).await?,
            };
            if matches!(evaluated.value, Js::Undefined) {
                continue;
            }
            let declared_list = declares_a_list(schema, record_type, &line.name).map_err(thrown)?;
            fields.set(line.name.clone(), coerce_for_cardinality(evaluated.value, field, declared_list));
            let trail = self.trail_of(&evaluated.prov, scope);
            match provenance.iter_mut().find(|(n, _)| *n == line.name) {
                Some(slot) => slot.1 = trail,
                None => provenance.push((line.name.clone(), trail)),
            }
            if let Some(mode) = line.semantics {
                match semantics.iter_mut().find(|(n, _): &&mut (String, FieldWriteMode)| *n == line.name) {
                    Some(slot) => slot.1 = mode,
                    None => semantics.push((line.name.clone(), mode)),
                }
            }
        }
        let mut evidence = Vec::new();
        for (name, trail) in &provenance {
            let direct = trail.as_ref().and_then(|t| t.direct).map(|id| self.origin(id));
            if let Some(origin) = direct
                && matches!(unique::get(&origin, "kind"), Js::String(kind) if kind == "extraction")
                && unique::get(&origin, "quote").truthy()
            {
                evidence.push((name.clone(), env::object_of(vec![("quote", unique::get(&origin, "quote")), ("type", Js::str("extraction"))])));
            }
        }
        let resources = self.write_resources(lines, scope);
        Ok(Fields { fields: Js::object(fields), provenance, semantics, descriptor, evidence, resources })
    }

    /// `collectWriteResources`: the names each field's text reads (field
    /// names in backticks, and a name after a dot, are not names), and of
    /// those bound to what an extraction yielded, the source content it
    /// was read from, once each by id.
    fn write_resources(&self, lines: &[Line], scope: &Scope) -> Vec<Js> {
        let mut seen: Vec<String> = Vec::new();
        let mut out = Vec::new();
        for line in lines {
            for name in referenced_identifiers(&line.slot.raw) {
                let Some(Binding::Extracted { emission, .. }) = scope.resolve(&name) else { continue };
                for resource in &emission.resources {
                    // `resource.id ?? resource.externalId`.
                    let key = match unique::get(resource, "id") {
                        id if id.is_nullish() => unique::get(resource, "externalId"),
                        id => id,
                    };
                    let key = (!matches!(key, Js::Undefined)).then(|| key.to_js_string());
                    if let Some(key) = key {
                        if seen.contains(&key) {
                            continue;
                        }
                        seen.push(key);
                    }
                    out.push(resource.clone());
                }
            }
        }
        out
    }

    /// A slot evaluated as `evaluateSlot` evaluates it: lowered, its literals
    /// citing the slot's span.
    pub(crate) async fn evaluate_slot(&self, slot: &ast::ExprSlot, scope: &Rc<Scope>) -> Result<Evaluated, Stop> {
        if let Some((staged, scratch)) = self.staged(slot, scope).await? {
            let evaluated = Box::pin(self.evaluate_slot(&staged, &scratch)).await?;
            return Ok(out_of(evaluated, &scratch));
        }
        let expr = self.lowered_expression(slot).map_err(thrown)?;
        self.evaluate(&expr, scope, slot).await
    }

    pub(crate) fn trail_of(&self, prov: &Prov, scope: &Scope) -> Option<Trail> {
        match prov {
            Prov::Binding(name) => crate::eval::Names::value(scope, name).and_then(|b| b.trail),
            Prov::Built(trail) => Some(trail.clone()),
        }
    }

    /// `uniqueByIdentity`: the clauses' key branches, the literal values a
    /// key compared with, and each clause's conjuncts that narrow what its
    /// key finds.
    pub(crate) fn unique_by_identity(&self, unique_by: &[ast::UniqueClause], target: &Target) -> Result<Identity, Stop> {
        let mut branches = Vec::new();
        let mut overlay: Vec<(String, Js)> = Vec::new();
        let mut narrowings = Vec::new();
        for clause in unique_by {
            let mut all: Vec<(String, bool)> = Vec::new();
            let mut non_key: Vec<Expression> = Vec::new();
            for part in unique::split_conjuncts(&clause.predicate.raw) {
                let slot = ast::ExprSlot { raw: part.raw.clone(), span: clause.predicate.span, eager: false };
                let expr = crate::run::lowered(&slot, |tree| movement_parser::lowering::lower_expression(tree, &slot.raw), "expression").map_err(thrown)?;
                for conjunct in unique::and_conjuncts(&expr) {
                    match unique::identity_key(conjunct) {
                        None => non_key.push(conjunct.clone()),
                        Some(Key::Compared { name, with }) => {
                            all.push((name.clone(), part.fuzzy));
                            if let Some(value) = unique::static_of(with) {
                                match overlay.iter_mut().find(|(n, _)| *n == name) {
                                    Some(slot) => slot.1 = value,
                                    None => overlay.push((name, value)),
                                }
                            }
                        }
                        Some(Key::Bare(name)) => {
                            let field = target.parents.iter().find(|p| p.handle_name == name).map_or(name, |p| p.edge_name.clone());
                            all.push((field, part.fuzzy));
                        }
                    }
                }
            }
            if all.is_empty() {
                return Err(thrown(Failure::unsupported(
                    &format!("a 'unique by' clause with no key ('{}')", clause.predicate.raw),
                    "add the field or parent that finds the record, or move the test onto a WHERE on the target",
                )));
            }
            let narrowing = match non_key.len() {
                0 => None,
                1 => non_key.pop(),
                _ => Some(Expression::Logical { op: movement_parser::lowering::expression::LogicalOp::And, operands: non_key }),
            };
            narrowings.push(narrowing);
            branches.push(unique::branch(all));
        }
        Ok(Identity { branches, overlay, narrowings })
    }

    /// `identityShortlist`: one search by every key together, or, when a
    /// clause narrows, one per key, each narrowed by its clause, merged in key
    /// order with the first sighting kept.
    async fn identity_shortlist(&self, target: &Target, resolve_record: &Js, constraints: &Js, narrowings: &[Option<Expression>]) -> Result<Vec<Js>, Stop> {
        if narrowings.iter().all(Option::is_none) {
            return self.search(target, resolve_record, constraints).await;
        }
        let all = unique::branches(constraints);
        // The authored keys follow the target's own, which no clause narrows.
        let native = all.len() - narrowings.len();
        let mut shortlist: Vec<Js> = Vec::new();
        let mut seen: Vec<Js> = Vec::new();
        for (index, key) in all.iter().enumerate() {
            let mut only = JsObject::new();
            only.set("any".into(), Js::array(vec![key.clone()]));
            let found = self.search(target, resolve_record, &Js::object(only)).await?;
            let kept = match index.checked_sub(native).and_then(|i| narrowings[i].as_ref()) {
                Some(narrowing) => self.narrow_by_predicate(target, found, narrowing).await?,
                None => found,
            };
            for candidate in kept {
                let id = unique::get(&candidate, "externalId");
                if seen.iter().any(|s| js::same_value_zero(s, &id)) {
                    continue;
                }
                seen.push(id);
                shortlist.push(candidate);
            }
        }
        Ok(shortlist)
    }

    /// `resolveEntity`'s candidates.
    async fn search(&self, target: &Target, resolve_record: &Js, constraints: &Js) -> Result<Vec<Js>, Stop> {
        let mut search = JsObject::new();
        search.set("record".into(), resolve_record.clone());
        search.set("recordType".into(), Js::str(target.record_type.clone()));
        search.set("candidates".into(), Js::array(vec![]));
        search.set("constraints".into(), constraints.clone());
        let found = self.store_call(&target.adapter, "resolveEntity", Js::object(search)).await.map_err(thrown)?;
        Ok(match unique::get(&found, "candidates") {
            Js::Array(list) => list.items().clone(),
            _ => Vec::new(),
        })
    }

    /// `narrowCandidatesByPredicate`: each candidate's own fields (its record
    /// read when the search's snapshot lacks one the test reads) against the
    /// clause's other conjuncts.
    async fn narrow_by_predicate(&self, target: &Target, candidates: Vec<Js>, predicate: &Expression) -> Result<Vec<Js>, Stop> {
        let fields = crate::filter::pure_leaf_keys(predicate).ok_or_else(|| {
            thrown(Failure::unsupported("a 'unique by' test that reads beyond the candidate", "move it onto a WHERE on the target"))
        })?;
        let mut kept = Vec::new();
        for candidate in candidates {
            let mut data = match unique::get(&candidate, "data") {
                Js::Object(object) => JsObject::clone_of(&object),
                _ => JsObject::new(),
            };
            let lacks = fields.iter().any(|f| data.get(f).is_none());
            if lacks && target.adapter.has("readRecord") {
                let mut read = JsObject::new();
                read.set("recordType".into(), Js::str(target.record_type.clone()));
                read.set("externalId".into(), unique::get(&candidate, "externalId"));
                if let Js::Object(current) = self.store_call(&target.adapter, "readRecord", Js::object(read)).await.map_err(thrown)? {
                    for (k, v) in current.entries() {
                        data.set(k.clone(), v.clone());
                    }
                }
            }
            if self.predicate_holds(predicate, &data).await? {
                kept.push(candidate);
            }
        }
        Ok(kept)
    }

    /// `evaluatePredicate` over one record, a `WITHIN` measured from the
    /// host's clock, asked once for the record (run.ts `decideWithClock`).
    async fn predicate_holds(&self, predicate: &Expression, data: &JsObject) -> Result<bool, Stop> {
        let read = |name: &str| data.get(name).cloned().unwrap_or(Js::Undefined);
        let now = std::cell::RefCell::new(None);
        let now = &now;
        let ask = |_: movement_parser::lowering::expression::FilterOperator, l: Js, r: Js| -> crate::filter::Comparing<'_> {
            Box::pin(async move { self.within(l, r, now).await })
        };
        match crate::filter::evaluate_predicate_with(predicate, &read, crate::filter::PredicateOptions { ask: Some(&ask), read_field: None, call: None }).await {
            Ok(value) => Ok(value.truthy()),
            Err(error) => Err(thrown(Failure::of_eval(error, "the Rust engine does not reproduce it"))),
        }
    }

    /// `identityRecord`.
    pub(crate) fn identity_record(&self, fields: &Js, overlay: &[(String, Js)], constraints: &Js, target: &Target) -> Js {
        let mut record = JsObject::new();
        if let Js::Object(fields) = fields {
            for (k, v) in fields.entries() {
                record.set(k.clone(), v.clone());
            }
        }
        for (k, v) in overlay {
            record.set(k.clone(), v.clone());
        }
        let mut constraint_fields: Vec<String> = Vec::new();
        for branch in unique::branches(constraints) {
            for entry in unique::entries(&branch) {
                let field = unique::field_of(&entry);
                if !constraint_fields.contains(&field) {
                    constraint_fields.push(field);
                }
            }
        }
        for field in &constraint_fields {
            if unique::is_blank(record.get(field).unwrap_or(&Js::Undefined)) {
                record.set(field.clone(), Js::Null);
            }
        }
        for parent in &target.parents {
            if matches!(parent.external_id, Js::Undefined) {
                continue;
            }
            if constraint_fields.contains(&parent.edge_name) {
                let mut id = JsObject::new();
                id.set("id".into(), parent.external_id.clone());
                record.set(parent.edge_name.clone(), Js::object(id));
            }
        }
        Js::object(record)
    }

    /// `resolveIdentity`: the shortlist (each key's candidates narrowed by
    /// its clause), then the target's WHERE over what is left, then the rules
    /// and, when they cannot say, the judge. The candidate chosen, and why
    /// the judge could not be asked, if it could not.
    pub(crate) async fn resolve_identity(
        &self,
        target: &Target,
        asserted: &Js,
        resolve_record: &Js,
        constraints: &Js,
        narrowings: &[Option<Expression>],
        scope: &Rc<Scope>,
    ) -> Result<(Option<Js>, Option<String>), Stop> {
        let shortlist = self.identity_shortlist(target, resolve_record, constraints, narrowings).await?;
        // The target's WHERE runs last, on the smallest list: it reads each
        // candidate as the record it is.
        let candidates = if target.where_.is_empty() { shortlist } else { self.narrow_by_target_where(target, shortlist, scope).await? };
        let (chosen, judge_unavailable) = match unique::arbitrate_without_judge(asserted, &candidates, constraints).map_err(|message| thrown(Failure::Engine { class: crate::eval::ErrorClass::Error, message }))? {
            Some(decided) => (decided, None),
            None => self.judge(asserted, &candidates, &target.record_type, constraints).await?,
        };
        Ok((chosen.and_then(|i| candidates.get(i)).cloned(), judge_unavailable))
    }

    /// The judge (`llm.arbitrateEntities`), a priced call: the index it
    /// picked, and why it could not judge, if it could not.
    async fn judge(&self, asserted: &Js, candidates: &[Js], record_type: &str, constraints: &Js) -> Result<(Option<usize>, Option<String>), Stop> {
        self.admit_model_call().map_err(thrown)?;
        let request = host::llm::arbitrate_entities(
            self.segment(),
            host::llm::Arbitration {
                asserted: self.encode(asserted).map_err(Stop::Thrown)?,
                candidates: self.encode(&Js::array(candidates.to_vec())).map_err(Stop::Thrown)?,
                record_type,
                constraints: self.encode(constraints).map_err(Stop::Thrown)?,
                language_version: self.language_version(),
            },
            self.ledger.budget(),
        );
        let answer = self.ask(request).await.map_err(thrown)?.unwrap_or(Json::Null);
        // A priced call: what it spent is charged, a refusal included,
        // before the answer is read (run_context.ts `charged`).
        self.ledger
            .charge(answer.get("cost"))
            .map_err(|message| thrown(Failure::Engine { class: crate::eval::ErrorClass::Error, message }))?;
        if let Some(error) = answer.get("error") {
            // A budget refusal is the run's cap, in the run's own figures.
            if error.get("kind").and_then(Json::as_str) == Some("budget")
                && let Some(cap) = self.ledger.refused()
            {
                return Err(thrown(Failure::CapExceeded(cap)));
            }
            let message = error.get("message").and_then(Json::as_str).unwrap_or_default().to_string();
            return Err(thrown(Failure::Engine { class: crate::eval::ErrorClass::Error, message }));
        }
        // Checked here, where every host's answer passes, so an index that
        // names no candidate offered is noted on any host, not taken as none.
        Ok(judge_verdict(&answer, candidates.len()))
    }

    /// `narrowCandidatesByTargetWhere`: each candidate read as the record it
    /// is — its snapshot under what `readRecord` answers, a stable position
    /// of the handle's type read through the target graph as a source — and
    /// kept when every WHERE on the target holds of it, the hop's alias
    /// naming it. The shortlist's order is kept.
    async fn narrow_by_target_where(&self, target: &Target, candidates: Vec<Js>, scope: &Rc<Scope>) -> Result<Vec<Js>, Stop> {
        if candidates.is_empty() {
            return Ok(candidates);
        }
        let graph = target.graph.as_ref().expect("a target WHERE is a system's: a local edge refuses one");
        let read = self.instance_read(graph).await.map_err(thrown)?;
        let adapter = &target.adapter;
        let record_type = target.handle_type.clone().unwrap_or_else(|| target.record_type.clone());
        let mut kept = Vec::new();
        for candidate in candidates {
            let external_id = unique::get(&candidate, "externalId");
            let current = if adapter.has("readRecord") {
                let mut read = JsObject::new();
                read.set("recordType".into(), Js::str(target.record_type.clone()));
                read.set("externalId".into(), external_id.clone());
                self.store_call(adapter, "readRecord", Js::object(read)).await.map_err(thrown)?
            } else {
                Js::Null
            };
            let mut data = JsObject::new();
            let url = unique::get(&candidate, "url");
            if !matches!(url, Js::Undefined) {
                data.set("url".into(), url);
            }
            for bag in [unique::get(&candidate, "data"), current] {
                if let Js::Object(bag) = bag {
                    for (k, v) in bag.entries() {
                        data.set(k.clone(), v.clone());
                    }
                }
            }
            let position = crate::traverse::stable_position(Js::str(adapter.adapter_type.clone()), Js::str(record_type.clone()), external_id, Js::object(data));
            let landed = Rc::new(crate::bindings::Landed::new(position, None, read.clone()));
            landed.declare(position_type(read.graph.schema.as_ref(), &record_type).map_err(thrown)?.map(str::to_string));
            let mut passes = true;
            for where_ in &target.where_ {
                let at = scope.child();
                if let Some(alias) = &where_.alias {
                    at.declare(alias.clone(), Binding::Landed(landed.clone()));
                }
                if !self.evaluate_in(&where_.filter, &at, None, Some(landed.clone())).await?.value.truthy() {
                    passes = false;
                    break;
                }
            }
            if passes {
                kept.push(candidate);
            }
        }
        Ok(kept)
    }

    /// `findThenWrite`: the search, the rules and the judge, then an update
    /// of what was found or a create. A write into a system keeps the record
    /// it found (`prior`), as its handle stands on it; one into a node this
    /// run built (a target with no graph) has no handle to read it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn find_then_write(
        &self,
        target: &Target,
        fields: &Fields,
        resolve_record: &Js,
        constraints: &Js,
        narrowings: &[Option<Expression>],
        parent_links: &[Js],
        scope: &Rc<Scope>,
    ) -> Result<Written, Stop> {
        let (chosen, judge_unavailable) = self.resolve_identity(target, &fields.fields, resolve_record, constraints, narrowings, scope).await?;
        if let Some(chosen) = chosen {
            let external_id = unique::get(&chosen, "externalId");
            if !matches!(external_id, Js::Undefined) {
                let locks = match target.adapter.local_edge() {
                    None => vec![LockRequest::exclusive(unique::record_lock_name(&target.adapter.adapter_type, &external_id))],
                    Some(edge) => self.local_update_locks(edge, &external_id, constraints, resolve_record, &fields.fields).await.map_err(thrown)?,
                };
                let prior = target.graph.as_ref().map(|graph| Prior {
                    data: candidate_data(&chosen),
                    target_type: target.handle_type.clone().unwrap_or_else(|| target.record_type.clone()),
                    graph: graph.clone(),
                });
                if let Some(updated) = self.apply_update(target, &external_id, fields, parent_links, locks, prior).await? {
                    return Ok(updated);
                }
            }
        }
        let mut created = self.apply_create(target, fields, parent_links).await?;
        if let Some(message) = judge_unavailable {
            created.record = with_key(&created.record, "note", Js::str(format!("judge unavailable: {message}; created rather than merged")));
        }
        Ok(created)
    }

    /// `applyUpdate`: the record held while its current values are read and
    /// merged into. `None` when the adapter reports it gone.
    pub(crate) async fn apply_update(
        &self,
        target: &Target,
        external_id: &Js,
        fields: &Fields,
        parent_links: &[Js],
        locks: Vec<LockRequest>,
        prior: Option<Prior>,
    ) -> Result<Option<Written>, Stop> {
        self.with_locks(locks, self.merge_into_record(target, external_id, fields, parent_links, prior)).await
    }

    /// `recordBefore`: the record an update found, as it
    /// stood — the snapshot its handle's `-[:@old]->` lands on, and the
    /// values the new handle reads for the fields the write did not send.
    /// What the engine already held, under the read the merge has just made;
    /// nothing here asks the adapter again.
    fn record_before(&self, target: &Target, external_id: &Js, prior: Option<Prior>, current: &Js) -> (Option<Rc<Handle>>, Option<Js>) {
        let Some(prior) = prior else { return (None, None) };
        let mut data = prior.data;
        if let Js::Object(current) = current {
            for (key, value) in current.entries() {
                data.set(key.clone(), value.clone());
            }
        }
        let reads = Js::object(JsObject::clone_of(&data));
        let mut record = JsObject::new();
        record.set("adapterType".into(), Js::str(target.adapter.adapter_type.clone()));
        record.set("recordType".into(), Js::str(target.record_type.clone()));
        record.set("externalId".into(), external_id.clone());
        record.set("created".into(), Js::Bool(false));
        record.set("committed".into(), Js::Bool(false));
        record.set("writtenValues".into(), Js::object(JsObject::new()));
        record.set("resultData".into(), Js::object(data));
        record.set("provenance".into(), Js::object(JsObject::new()));
        record.set("snapshot".into(), Js::Bool(true));
        let old = Handle::new(Rc::new(WriteRecord { object: Js::object(record) }), Old::Nothing, prior.target_type, prior.graph);
        (Some(Rc::new(old)), Some(reads))
    }

    async fn merge_into_record(&self, target: &Target, external_id: &Js, fields: &Fields, parent_links: &[Js], prior: Option<Prior>) -> Result<Option<Written>, Stop> {
        let adapter = &target.adapter;
        let keys: Vec<Js> = match &fields.fields {
            Js::Object(object) => object.entries().iter().map(|(k, _)| Js::str(k.clone())).collect(),
            _ => Vec::new(),
        };
        let current = if adapter.has("readRecord") {
            let mut read = JsObject::new();
            read.set("recordType".into(), Js::str(target.record_type.clone()));
            read.set("externalId".into(), external_id.clone());
            read.set("fieldIds".into(), Js::array(keys));
            self.store_call(adapter, "readRecord", Js::object(read)).await.map_err(thrown)?
        } else {
            Js::Null
        };
        let has_current = current.truthy();
        let (before, found) = self.record_before(target, external_id, prior, &current);
        let mut to_write = JsObject::new();
        if let Js::Object(object) = &fields.fields {
            for (field, value) in object.entries() {
                let mode = fields.semantics.iter().find(|(n, _)| n == field).map(|(_, m)| *m);
                let now = unique::get(&current, field);
                match mode {
                    Some(FieldWriteMode::Fill) => {
                        if !is_empty_field_value(&now) {
                            continue;
                        }
                        to_write.set(field.clone(), value.clone());
                    }
                    Some(mode @ (FieldWriteMode::Append | FieldWriteMode::AppendMissing)) => {
                        let current_list = to_field_array(&now);
                        let incoming = to_field_array(value);
                        let mut merged = current_list.clone();
                        for v in incoming {
                            let mut present = false;
                            if mode == FieldWriteMode::AppendMissing {
                                for c in &current_list {
                                    if deep_equal(c, &v).map_err(thrown)? {
                                        present = true;
                                        break;
                                    }
                                }
                            }
                            if !present {
                                merged.push(v);
                            }
                        }
                        let merged = Js::array(merged);
                        if has_current && deep_equal(&merged, &Js::array(current_list)).map_err(thrown)? {
                            continue;
                        }
                        to_write.set(field.clone(), merged);
                    }
                    None => {
                        if has_current && deep_equal(value, &now).map_err(thrown)? {
                            continue;
                        }
                        to_write.set(field.clone(), value.clone());
                    }
                }
            }
        }
        let parents = parent_summaries(parent_links);
        let changed = !to_write.entries().is_empty();
        // An extract-fed write whose fields all match still records its
        // source content against the record.
        if !changed && fields.resources.is_empty() && parent_links.is_empty() {
            let mut record = record_head(adapter, &target.record_type, false, !adapter.dry, external_id.clone());
            record.set("writtenValues".into(), Js::object(JsObject::new()));
            if let Some(found) = found {
                record.set("foundData".into(), found);
            }
            record.set("outcome".into(), Js::str("noop"));
            record.set("provenance".into(), Js::object(JsObject::new()));
            if let Some(parents) = parents {
                record.set("parents".into(), parents);
            }
            return Ok(Some(Written { record: Js::object(record), before, warnings: Vec::new() }));
        }
        let to_write = Js::object(to_write);
        let mut update = JsObject::new();
        update.set("recordType".into(), Js::str(target.record_type.clone()));
        update.set("externalId".into(), external_id.clone());
        update.set("fields".into(), to_write.clone());
        update.set("evidence".into(), fields.evidence_for(&to_write));
        if !fields.resources.is_empty() {
            update.set("resources".into(), Js::array(fields.resources.clone()));
        }
        update.set("mutationContext".into(), self.mutation_context.borrow().clone());
        update.set("parentLinks".into(), Js::array(parent_links.to_vec()));
        let updated = self.store_call(adapter, "updateRecord", Js::object(update)).await.map_err(|failure| thrown(Refusal::or_failure(failure, target)))?;
        if let Js::Object(object) = &updated
            && object.get("notFound").is_some()
        {
            return Ok(None);
        }
        let warnings = self.write_warnings(WriteWarned { adapter, record_type: &target.record_type, external_id, answer: &updated });
        let association = unique::get(&updated, "association");
        if matches!(&association, Js::String(a) if a == "unsupported") {
            let parent = &parent_links[0];
            // The write fails with no result to carry them on: traced here,
            // ahead of the failed write's own entry.
            warnings.into_iter().for_each(|warning| self.trace(warning));
            return Err(thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!(
                    "'{}' cannot attach an existing {} to {} {} through {}",
                    adapter.adapter_type,
                    target.record_type,
                    unique::get(parent, "recordType").to_js_string(),
                    unique::get(parent, "externalId").to_js_string(),
                    unique::get(parent, "edgeName").to_js_string(),
                ),
            )));
        }
        let mut record = record_head(adapter, &target.record_type, false, !adapter.dry, external_id.clone());
        record.set("writtenValues".into(), to_write);
        record.set("resultData".into(), write_result_data(&updated));
        if let Some(found) = found {
            record.set("foundData".into(), found);
        }
        record.set("outcome".into(), Js::str(if changed { "update" } else { "attach" }));
        record.set("provenance".into(), Js::object(JsObject::new()));
        if let Some(parents) = parents {
            record.set("parents".into(), parents);
        }
        if let Js::String(a) = &association
            && (a == "made" || a == "already")
        {
            record.set("association".into(), association.clone());
        }
        Ok(Some(Written { record: Js::object(record), before, warnings }))
    }

    /// `applyCreate`: the required-field gate, then the create.
    async fn apply_create(&self, target: &Target, fields: &Fields, parent_links: &[Js]) -> Result<Written, Stop> {
        let satisfied: Vec<String> = parent_links.iter().map(|p| unique::get(p, "edgeName").to_js_string()).collect();
        let is_root = target.parents.is_empty();
        let described: Vec<Js> = match unique::get(&fields.descriptor, "fields") {
            Js::Array(list) => list.items().clone(),
            _ => Vec::new(),
        };
        let missing: Vec<String> = described
            .iter()
            .filter(|f| {
                let hide = unique::get(f, "hideOn");
                unique::get(f, "required").truthy()
                    && unique::get(f, "writable").truthy()
                    && !(matches!(&hide, Js::String(h) if h == "root") && is_root)
                    && !(matches!(&hide, Js::String(h) if h == "child") && !is_root)
            })
            .map(|f| unique::get(f, "displayName").to_js_string())
            .filter(|name| is_empty_write_value(&unique::get(&fields.fields, name)) && !satisfied.contains(name))
            .collect();
        if !missing.is_empty() {
            let label = match unique::get(&fields.descriptor, "displayName") {
                Js::Undefined | Js::Null => target.record_type.clone(),
                other => other.to_js_string(),
            };
            return Err(thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!(
                    "cannot create a {label} record: required field(s) {} have no value",
                    missing.iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(", ")
                ),
            )));
        }
        let adapter = &target.adapter;
        let mut create = JsObject::new();
        create.set("recordType".into(), Js::str(target.record_type.clone()));
        create.set("fields".into(), fields.fields.clone());
        create.set("evidence".into(), fields.evidence_for(&fields.fields));
        if !fields.resources.is_empty() {
            create.set("resources".into(), Js::array(fields.resources.clone()));
        }
        create.set("mutationContext".into(), self.mutation_context.borrow().clone());
        create.set("parentLinks".into(), Js::array(parent_links.to_vec()));
        create.set("bridgeToExternal".into(), Js::Undefined);
        let created = self.store_call(adapter, "createRecord", Js::object(create)).await.map_err(|failure| thrown(Refusal::or_failure(failure, target)))?;
        let warnings = self.write_warnings(WriteWarned { adapter, record_type: &target.record_type, external_id: &unique::get(&created, "externalId"), answer: &created });
        let mut record = record_head(adapter, &target.record_type, true, !adapter.dry, unique::get(&created, "externalId"));
        record.set("writtenValues".into(), fields.fields.clone());
        record.set("resultData".into(), write_result_data(&created));
        record.set("outcome".into(), Js::str("create"));
        record.set("provenance".into(), Js::object(JsObject::new()));
        if let Some(parents) = parent_summaries(parent_links) {
            record.set("parents".into(), parents);
        }
        Ok(Written { record: Js::object(record), before: None, warnings })
    }

    /// `executePositionWrite`: an update by the id of the record the alias
    /// stands on — a write's handle, or a traversed record.
    async fn position_write(&self, alias: &str, lines: &[Line], binding_name: Option<&str>, scope: &Rc<Scope>) -> Result<Bound, Stop> {
        let binding = self.record_in_scope(alias, scope).map_err(thrown)?;
        let PositionTarget { target, graph, external_id } = self.position_target_of(alias, binding.clone(), RecordUse::Update).await?;
        let fields = self.write_fields(lines, &target, scope).await?;
        let lock = unique::record_lock_name(&target.adapter.adapter_type, &external_id);
        let prior = Prior {
            data: known_record_data(binding.as_ref()),
            target_type: target.record_type.clone(),
            graph,
        };
        if let Some(Binding::Landed(landed)) = &binding {
            landed.void_carried();
        }
        let Some(written) = self.apply_update(&target, &external_id, &fields, &[], vec![LockRequest::exclusive(lock)], Some(prior)).await? else {
            return Err(thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!(
                    "'write {alias} {{ … }}' — the record ({} {}) no longer exists",
                    target.adapter.adapter_type,
                    external_id.to_js_string()
                ),
            )));
        };
        // Through a write's handle, the record before this write is that
        // handle as it stood — its own `@old` included, so the chain walks
        // back through every write — and `write org { … }` is a mutation of
        // the record `org` names, not a rebinding: the handle moves on to the
        // new record in place, so every scope holding it (an enclosing body
        // past an `if` arm, a closure, a second name) reads the update. A
        // found record or a landing is snapshotted from what was known of it
        // (the merge did that above).
        let into = match &binding {
            Some(Binding::Handle(handle)) if is_written_handle(handle) => Some(handle.clone()),
            _ => None,
        };
        let mut written = match &into {
            Some(handle) => Written { before: Some(handle.snapshot()), ..written },
            None => written,
        };
        let warnings = std::mem::take(&mut written.warnings);
        let handle = self.record_write(written, Recorded { binding_name, scope, target: &target, provenance: &fields.provenance, into: into.as_ref() });
        Ok(Bound { binding: Binding::Handle(handle), warnings })
    }

    /// `resolvePositionWriteTarget`: the record an alias stands on, as an
    /// update's (or a delete's) destination, and its id. A traversed record
    /// is written through its graph's target adapter, under the type its
    /// position names; a handle under the type it stands on.
    pub(crate) async fn position_target(&self, alias: &str, scope: &Rc<Scope>, use_: RecordUse<'_>) -> Result<PositionTarget, Stop> {
        self.position_target_of(alias, self.record_in_scope(alias, scope).map_err(thrown)?, use_).await
    }

    /// What `alias` names, the event parameter as the record the event fired
    /// on (its source position), so a write or a delete reaches that record.
    pub(crate) fn record_in_scope(&self, alias: &str, scope: &Scope) -> Result<Option<Binding>, Failure> {
        self.record_of_binding(scope.resolve(alias))
    }

    /// `binding`, the event parameter read as the record the event fired on,
    /// and a value that holds one record read as that record: a record is
    /// the same record whichever expression picked it (`reduce` hands back a
    /// member unchanged, held in a value).
    pub(crate) fn record_of_binding(&self, binding: Option<Binding>) -> Result<Option<Binding>, Failure> {
        Ok(match binding {
            Some(Binding::Event) => Some(self.event_record()?),
            Some(Binding::Value(value)) => match crate::record::binding_of(&value.value) {
                Some(record) if crate::record::is_one_record(&record) => Some(record),
                _ => Some(Binding::Value(value)),
            },
            other => other,
        })
    }

    /// `resolvePositionWriteTarget` of a binding in hand, `alias` naming it
    /// in the messages.
    pub(crate) async fn position_target_of(&self, alias: &str, binding: Option<Binding>, use_: RecordUse<'_>) -> Result<PositionTarget, Stop> {
        let unstable = || {
            let message = match use_ {
                RecordUse::Update | RecordUse::Delete => format!(
                    "can't update '{alias}' — it has no stable record to update (an inbound payload, an extracted node, or a write that produced no record). Create a new record instead"
                ),
                RecordUse::LinkEnd(at) => format!("{at}: '{alias}' has no stable record to link (an inbound payload, an extracted node, or a write that produced no record)"),
            };
            thrown(Failure::engine("MOVENG_RUNTIME", message))
        };
        let action = use_.verb();
        let target = |adapter, record_type, graph: Rc<InstanceBinding>, external_id| PositionTarget {
            target: Target { adapter, record_type, graph: Some(graph.clone()), parents: Vec::new(), handle_type: None, where_: Vec::new() },
            graph,
            external_id,
        };
        match binding {
            None => Err(thrown(Failure::engine("MOVENG_RUNTIME", format!("'{alias}' is not in scope — the checker should have caught this")))),
            Some(Binding::Landed(landed)) => {
                let position = &landed.position();
                if !crate::traverse::is_stable(position) {
                    return Err(unstable());
                }
                let Some(record_type) = crate::traverse::record_type(position) else {
                    return Err(thrown(Failure::engine(
                        "MOVENG_RUNTIME",
                        format!("can't {action} '{alias}' — its record type is unknown (an un-narrowed position). Narrow it with an IS test first"),
                    )));
                };
                let instance = landed.read.graph.clone();
                let adapter = self.target_adapter(&instance).await?;
                Ok(target(adapter, record_type, instance, crate::traverse::record_id(position)))
            }
            Some(Binding::Handle(handle)) => {
                let external_id = handle.record().get("externalId");
                if matches!(external_id, Js::Undefined) {
                    return Err(unstable());
                }
                let adapter = self.target_adapter(&handle.graph).await?;
                Ok(target(adapter, handle.target_type.clone(), handle.graph.clone(), external_id))
            }
            Some(other) => {
                let message = match use_ {
                    RecordUse::Update | RecordUse::Delete => format!(
                        "'{alias}' is {} — '{}' needs a record position (a traversal alias or a prior write result)",
                        describe_binding(&other),
                        use_.statement(alias)
                    ),
                    RecordUse::LinkEnd(at) => format!(
                        "{at}: '{alias}' is {} — a link joins one record to one record (a traversal alias, the record a listen hands its function, or a prior write result)",
                        describe_binding(&other)
                    ),
                };
                Err(thrown(Failure::engine("MOVENG_RUNTIME", message)))
            }
        }
    }

    /// `recordWrite`: the firing record finished — each written field's
    /// trail summarised, the binding's name, the interned origin — onto the
    /// run's writes, and the handle bound: a new one, or `into` moved on to
    /// the record in place (`write org { … }`). A write
    /// through a rehearsing adapter changed nothing, so a record it found
    /// stood before the write exactly as the handle shows it: its `@old` is
    /// the handle itself.
    pub(crate) fn record_write(&self, written: Written, recorded: Recorded<'_>) -> Rc<Handle> {
        let Recorded { binding_name, scope, target, provenance, into } = recorded;
        let Written { record, before, .. } = written;
        let write_index = self.writes.borrow().len();
        let Js::Object(object) = &record else { unreachable!("a write record is an object") };
        let mut object = JsObject::clone_of(object);
        self.summarise_written(&mut object, provenance, binding_name);
        let external_id = object.get("externalId").cloned().unwrap_or(Js::Undefined);
        let mut origin = vec![("kind", Js::str("write")), ("writeIndex", Js::Number(write_index as f64))];
        if !matches!(external_id, Js::Undefined) {
            origin.push(("externalId", external_id.clone()));
        }
        object.set("origin".into(), env::object_of(origin));
        let record = Rc::new(WriteRecord { object: Js::object(object) });
        self.append_write(record.clone());
        let old = match before {
            None => Old::Nothing,
            Some(_) if target.adapter.dry => Old::Itself,
            Some(before) => Old::Was(before),
        };
        let handle = match into {
            Some(handle) => {
                handle.move_to(record, old);
                handle.clone()
            }
            None => Rc::new(Handle::new(
                record,
                old,
                target.handle_type.clone().unwrap_or_else(|| target.record_type.clone()),
                target.graph.clone().expect("a write bound as a handle is in a system"),
            )),
        };
        if let Some(name) = binding_name {
            scope.declare(name, Binding::Handle(handle.clone()));
        }
        handle
    }

    /// The firing record's `provenance` for each field it wrote, and the
    /// name it was bound to.
    pub(crate) fn summarise_written(&self, object: &mut JsObject, provenance: &[(String, Option<Trail>)], binding_name: Option<&str>) {
        let mut summarised = JsObject::new();
        if let Js::Object(written) = object.get("writtenValues").cloned().unwrap_or(Js::Undefined) {
            for (field, _) in written.entries() {
                let trail = provenance.iter().find(|(n, _)| n == field).and_then(|(_, t)| t.clone()).unwrap_or_default();
                summarised.set(field.clone(), Js::array(trail.origins.iter().map(|&id| self.summarised_origin(id)).collect()));
            }
        }
        object.set("provenance".into(), Js::object(summarised));
        if let Some(name) = binding_name {
            object.set("bindingName".into(), Js::str(name));
        }
    }

    /// `readBindingField` for a record the run holds in hand: a node's field
    /// with its own trail, an extraction's, or a handle's with the read's
    /// origin.
    pub(crate) fn binding_field(&self, binding: &Binding, field: &str) -> Result<Evaluated, EvalError> {
        let handle = match binding {
            Binding::Handle(handle) => handle,
            Binding::Node(node) => return crate::node::node_field(&node.borrow(), field),
            Binding::Extracted { emission, .. } => return emission_field(emission, field),
            other => return Err(EvalError::engine("MOVENG_RUNTIME", format!("{} is not a record in hand", describe_binding(other)))),
        };
        let schema = handle.graph.schema.as_ref();
        let position = position_type(schema, &handle.target_type).map_err(Failure::into_eval)?;
        let declared = crate::file::declared_field_type(schema, position, field).map_err(Failure::into_eval)?;
        let value = crate::traverse::as_declared(schema, declared, handle.record().field(field)?);
        let trail = match handle.record().get("origin") {
            Js::Object(origin) => {
                let mut read = JsObject::clone_of(&origin);
                read.set("field".into(), Js::str(field));
                let id = self.mint_origin(Js::object(read));
                Trail { origins: vec![id], direct: Some(id) }
            }
            _ => Trail::default(),
        };
        Ok(Evaluated { value, prov: Prov::Built(trail) })
    }

    /// A target adapter's method: the host's for an instance it resolved,
    /// this engine's own for a run-built node's edge.
    pub(crate) async fn store_call(&self, adapter: &TargetAdapter, method: &str, args: Js) -> Result<Js, Failure> {
        match &adapter.through {
            Through::Host(instance) => self.call_adapter(instance, method, args).await,
            Through::Local(edge) => self.local_call(edge, method, args).await,
        }
    }

    /// A write's answered `warnings`, each a warning on the run naming the
    /// connection and the record; the write has landed, so a `warnings` the
    /// run cannot read is one warning and never a failure.
    pub(crate) fn write_warnings(&self, written: WriteWarned<'_>) -> Vec<TraceEntry> {
        let WriteWarned { adapter, record_type, external_id, answer } = written;
        let at = format!("{} {record_type} {}", adapter.adapter_type, external_id.to_js_string());
        let texts = match unique::get(answer, "warnings") {
            Js::Undefined | Js::Null => return Vec::new(),
            Js::Array(list) => list
                .items()
                .iter()
                .map(|item| match item {
                    Js::String(text) => Some(text.to_string()),
                    _ => None,
                })
                .collect::<Option<Vec<String>>>(),
            _ => None,
        };
        let messages = texts.unwrap_or_else(|| vec!["the module answered warnings that are not a list of text".to_string()]);
        messages.into_iter().map(|text| TraceEntry::Warning { code: "MOVENG_WRITE_WARNING".into(), message: Some(format!("{at}: {text}")) }).collect()
    }

    /// The warnings of a link, an unlink or a delete, which have no trace
    /// entry of their own.
    pub(crate) fn trace_write_warnings(&self, written: WriteWarned<'_>) {
        for entry in self.write_warnings(written) {
            self.trace(entry);
        }
    }

    /// An adapter method with its one argument object, on the eval wire both
    /// ways. The host's error as data fails the statement as the
    /// TypeScript's stand-in raises it (host_adapter.ts `hostCallFailure`):
    /// the shim holds that very error, under the `ref` the error carries.
    pub(crate) async fn call_adapter(&self, instance: &Instance, method: &str, args: Js) -> Result<Js, Failure> {
        let answer = self.ask(self.budgeted(host::adapters::call(self.segment(), instance, method, self.encode(&args)?))).await?;
        self.adapter_answer(answer)
    }

    /// `request`, an `adapters.call`, with what the run may still spend
    /// (`budget`), as every priced call carries it: a host that lends the
    /// module the models role meters the module's asks against it.
    pub(crate) fn budgeted(&self, mut request: host::Request) -> host::Request {
        request.args["budget"] = self.ledger.budget();
        request
    }

    /// An `adapters.call` answer: the result off the eval wire, or the
    /// host's error as the stand-in raises it. What the call spent is
    /// charged first, failed or not, so the run's cap counts it before the
    /// segment's next priced call. An error of kind `budget` is a priced
    /// call's refusal: under a cap the run parks there, with none it is the
    /// host's failure like any other.
    pub(crate) fn adapter_answer(&self, answer: Option<Json>) -> Result<Js, Failure> {
        let (answer, cost) = host::call_answer(answer).map_err(|e| Failure::engine("MOVENG_RUNTIME", e))?;
        self.ledger.charge(cost.as_ref()).map_err(|message| Failure::Engine { class: crate::eval::ErrorClass::Error, message })?;
        match answer {
            host::CallAnswer::Result(Some(wire)) => self.wire.decode(&wire).map_err(|e| Failure::engine("MOVENG_RUNTIME", e)),
            host::CallAnswer::Result(None) => Ok(Js::Undefined),
            host::CallAnswer::Error(error) => match (error.get("kind").and_then(Json::as_str), self.ledger.refused()) {
                (Some("budget"), Some(cap)) => Err(Failure::CapExceeded(cap)),
                _ => Err(Failure::Host(HostError { detail: error })),
            },
        }
    }

    /// `EffectLocks.withLocks`: an effect run holding every lock it asks
    /// for — the run's own gates first, taken in name order (two effects
    /// wanting the same locks in another order cannot each hold one the
    /// other waits for), then the coarser cross-run names — let go however
    /// it ends. A lock the running flow already holds is not waited for.
    pub(crate) async fn with_locks<T>(&self, requests: Vec<LockRequest>, effect: impl std::future::Future<Output = Result<T, Stop>>) -> Result<T, Stop> {
        let held = self.held_locks.borrow().clone();
        let mut wanted: Vec<LockRequest> = Vec::new();
        for request in crate::flow::canonical_requests(requests) {
            match held.iter().find(|(name, _)| *name == request.name) {
                None => wanted.push(request),
                Some((_, LockMode::Exclusive)) => {}
                Some((_, mine)) if *mine == request.mode => {}
                Some(_) => {
                    return Err(thrown(Failure::engine(
                        "MOVENG_RUNTIME",
                        format!("an effect asked for '{}' on its own while already sharing it — the engine's effect locks are taken in the wrong order", request.name),
                    )));
                }
            }
        }
        if wanted.is_empty() {
            return effect.await;
        }
        let mut taken: Vec<Rc<crate::flow::Gate>> = Vec::new();
        for request in &wanted {
            let gate = self.gate(&request.name);
            gate.acquire(request.mode.clone()).await;
            taken.push(gate);
        }
        // After the run's own gates, so the run's flows queue among
        // themselves first and only one of them at a time waits on another
        // run.
        let names = crate::flow::cross_run_names(&wanted);
        let token = if names.is_empty() {
            Ok(None)
        } else {
            match self.ask(host::locks::acquire(self.segment(), &names)).await {
                Ok(held) => held
                    .as_ref()
                    .and_then(|answer| answer.get("token"))
                    .and_then(Json::as_str)
                    .map(|token| Some(token.to_string()))
                    .ok_or_else(|| thrown(Failure::engine("MOVENG_RUNTIME", format!("locks.acquire answered {held:?}, not {{token}}")))),
                Err(failure) => Err(thrown(failure)),
            }
        };
        let outcome = match token {
            Err(stop) => Err(stop),
            Ok(token) => {
                let before = self.held_locks.borrow().len();
                self.held_locks.borrow_mut().extend(wanted.iter().map(|r| (r.name.clone(), r.mode.clone())));
                let outcome = effect.await;
                self.held_locks.borrow_mut().truncate(before);
                // A release that fails is what the effect ends with, as a
                // throw in a `finally` is.
                match token {
                    Some(token) => match self.ask(host::locks::release(self.segment(), &token)).await {
                        Ok(_) => outcome,
                        Err(failure) => Err(thrown(failure)),
                    },
                    None => outcome,
                }
            }
        };
        for (gate, request) in taken.iter().zip(&wanted).rev() {
            gate.release();
            let mut gates = self.gates.borrow_mut();
            if gate.idle()
                && let Some(position) = gates.iter().position(|(name, held)| *name == request.name && Rc::ptr_eq(held, gate))
            {
                gates.remove(position);
            }
        }
        outcome
    }

    /// The run's gate for the lock `name`, made the first time it is asked.
    fn gate(&self, name: &str) -> Rc<crate::flow::Gate> {
        let mut gates = self.gates.borrow_mut();
        if let Some((_, gate)) = gates.iter().find(|(n, _)| n == name) {
            return gate.clone();
        }
        let gate = Rc::new(crate::flow::Gate::default());
        gates.push((name.to_string(), gate.clone()));
        gate
    }
}

/// A candidate's `{url?, ...data}`: the record as an identity search found it.
pub(crate) fn candidate_data(candidate: &Js) -> JsObject {
    let mut data = JsObject::new();
    let url = unique::get(candidate, "url");
    if !matches!(url, Js::Undefined) {
        data.set("url".into(), url);
    }
    if let Js::Object(bag) = unique::get(candidate, "data") {
        for (k, v) in bag.entries() {
            data.set(k.clone(), v.clone());
        }
    }
    data
}

/// `isWrittenHandle`: a handle a WRITE returned and that still names the
/// live record — not what a match found (or a link's row), and not a
/// snapshot reached through `-[:@old]->`.
fn is_written_handle(handle: &Handle) -> bool {
    let record = handle.record();
    matches!(record.get("kind"), Js::Undefined) && !matches!(record.get("snapshot"), Js::Bool(true))
}

/// `knownRecordData`: what the run already holds of the record a position
/// write names — a handle's values (as found, as answered, as written), or
/// the data a traversal fetched with the landing.
fn known_record_data(binding: Option<&Binding>) -> JsObject {
    let mut data = JsObject::new();
    let mut spread = |bag: Js| {
        if let Js::Object(bag) = bag {
            for (k, v) in bag.entries() {
                data.set(k.clone(), v.clone());
            }
        }
    };
    match binding {
        Some(Binding::Handle(handle)) => {
            let record = handle.record();
            for bag in ["foundData", "resultData", "writtenValues"] {
                spread(record.get(bag));
            }
        }
        Some(Binding::Landed(landed)) => {
            let position = crate::traverse::position_data(&landed.position());
            if crate::js::is_dict(&position) {
                spread(position);
            }
        }
        _ => {}
    }
    data
}

/// The most bytes of why the judge could not say that a run keeps. Short
/// enough that a write's note quoting it, cut mark and ending included,
/// stays under the 2 KB a run's history keeps of a note.
const JUDGE_MESSAGE_BYTES: usize = 1024;

/// What the judge's answer says among the `offered`: the candidate picked,
/// and why the judge could not say, if it could not. A judge that says it
/// was unavailable picked none, whatever index it sent beside that.
fn judge_verdict(answer: &Json, offered: usize) -> (Option<usize>, Option<String>) {
    if let Some(unavailable) = answer.get("judgeUnavailable").and_then(Json::as_str) {
        return (None, Some(judge_message(unavailable)));
    }
    match judged_index(answer, offered) {
        Ok(index) => (index, None),
        Err(why) => (None, Some(judge_message(&why))),
    }
}

/// Why the judge could not say, cut back to a whole character once it is
/// past `JUDGE_MESSAGE_BYTES`, with the mark a run's history gives a cut
/// value. Cut here, where it enters, so a write's note and a match's miss
/// carry the same text, and the words they add after it survive.
fn judge_message(message: &str) -> String {
    if message.len() <= JUDGE_MESSAGE_BYTES {
        return message.to_string();
    }
    let mut cut = JUDGE_MESSAGE_BYTES;
    while !message.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}… [cut from {} bytes]", &message[..cut], message.len())
}

/// The candidate the judge picked among the `offered`: its place, none
/// (`null` or absent), or, for any other index, why the judge could not say.
fn judged_index(answer: &Json, offered: usize) -> Result<Option<usize>, String> {
    let index = match answer.get("index") {
        None | Some(Json::Null) => return Ok(None),
        Some(index) => index,
    };
    match index.as_f64().filter(|i| *i >= 0.0 && i.fract() == 0.0) {
        Some(place) if place < offered as f64 => Ok(Some(place as usize)),
        Some(_) => Err(format!("the judge answered candidate {index}, which was not offered ({offered} were, numbered from 0)")),
        None => Err(format!("the judge answered {index}, which is not a candidate's number")),
    }
}

pub(crate) struct Identity {
    pub(crate) branches: Vec<Js>,
    pub(crate) overlay: Vec<(String, Js)>,
    /// Per authored clause, the conjuncts that narrow what its key finds.
    pub(crate) narrowings: Vec<Option<Expression>>,
}

pub(crate) fn thrown(failure: Failure) -> Stop {
    Stop::Thrown(failure)
}

/// The failure a statement's step stopped with, where the step can only
/// throw (a target's resolution).
pub(crate) fn failure_of(stop: Stop) -> Failure {
    match stop {
        Stop::Thrown(failure) => failure,
        _ => unreachable!("resolving a target only throws"),
    }
}

/// The first keys of a write record, in the TypeScript's order.
pub(crate) fn record_head(adapter: &TargetAdapter, record_type: &str, created: bool, committed: bool, external_id: Js) -> JsObject {
    let mut record = JsObject::new();
    record.set("adapterType".into(), Js::str(adapter.adapter_type.clone()));
    record.set("recordType".into(), Js::str(record_type));
    record.set("created".into(), Js::Bool(created));
    record.set("committed".into(), Js::Bool(committed));
    record.set("externalId".into(), external_id);
    record
}

fn with_key(record: &Js, key: &str, value: Js) -> Js {
    let Js::Object(object) = record else { return record.clone() };
    let mut object = JsObject::clone_of(object);
    object.set(key.into(), value);
    Js::object(object)
}

/// The parent links a write hands its adapter: each parent that produced a
/// record.
fn parent_links(target: &Target) -> Vec<Js> {
    target
        .parents
        .iter()
        .filter(|p| !matches!(p.external_id, Js::Undefined))
        .map(|p| {
            let mut link = JsObject::new();
            link.set("recordType".into(), Js::str(p.record_type.clone()));
            link.set("externalId".into(), p.external_id.clone());
            link.set("edgeName".into(), Js::str(p.edge_name.clone()));
            if let Some(data) = &p.data {
                link.set("data".into(), data.clone());
            }
            Js::object(link)
        })
        .collect()
}

/// `parentSummaries`.
fn parent_summaries(links: &[Js]) -> Option<Js> {
    if links.is_empty() {
        return None;
    }
    Some(Js::array(
        links
            .iter()
            .map(|link| {
                let mut summary = JsObject::new();
                for key in ["recordType", "externalId", "edgeName"] {
                    summary.set(key.into(), unique::get(link, key));
                }
                Js::object(summary)
            })
            .collect(),
    ))
}

/// `writeResultData`: the top-level `url`, then the data bag.
fn write_result_data(written: &Js) -> Js {
    let mut data = JsObject::new();
    let url = unique::get(written, "url");
    if !matches!(url, Js::Undefined) {
        data.set("url".into(), url);
    }
    if let Js::Object(bag) = unique::get(written, "data") {
        for (k, v) in bag.entries() {
            data.set(k.clone(), v.clone());
        }
    }
    Js::object(data)
}

/// `coerceValueForFieldCardinality`, by the module's `describe` entry for
/// the field; except that a list written to a field the catalog declares a
/// list (`declared_list`) is sent as the list: the checker typed the write by
/// the catalog, and a module whose `describe` leaves out `many` would
/// otherwise store the program's list as one joined text.
fn coerce_for_cardinality(value: Js, field: Option<&Js>, declared_list: bool) -> Js {
    if value.is_nullish() {
        return value;
    }
    let many = field.is_some_and(|f| matches!(unique::get(f, "cardinality"), Js::String(c) if c == "many"));
    match (&value, many) {
        (Js::Array(_), true) => value,
        (_, true) => Js::array(vec![value]),
        (Js::Array(_), false) if declared_list => value,
        (Js::Array(list), false) => {
            if field.is_some_and(|f| matches!(unique::get(f, "kind"), Js::String(k) if k == "json")) {
                return value.clone();
            }
            Js::str(list.items().iter().filter(|v| !v.is_nullish()).map(Js::to_js_string).collect::<Vec<_>>().join(", "))
        }
        _ => value,
    }
}

/// Whether the catalog declares `field` of a record written as `record_type`
/// a list (possibly absent, or branded): in the write shape the checker types
/// the write by (a root's, a create shape's, an update shape's, by the type
/// or the collection named), or in one of its discriminated variants.
fn declares_a_list(schema: Option<&InstanceSchema>, record_type: &str, field: &str) -> Result<bool, Failure> {
    let Some(schema) = schema else { return Ok(false) };
    let shape_of = |written: &str| {
        schema
            .writable_roots
            .get(written)
            .or_else(|| schema.create_shapes.as_ref().and_then(|shapes| shapes.get(written)))
            .or_else(|| schema.update_shapes.as_ref().and_then(|shapes| shapes.get(written)))
    };
    let shape = match shape_of(record_type) {
        Some(shape) => Some(shape),
        None => position_type(Some(schema), record_type)?.and_then(shape_of),
    };
    let Some(shape) = shape else { return Ok(false) };
    Ok(match shape.fields.get(field) {
        Some(ty) => is_list_type(ty),
        None => shape.discriminated.as_ref().is_some_and(|d| d.variants.values().any(|variant| variant.fields.get(field).is_some_and(is_list_type))),
    })
}

/// Whether a catalog field type is a list (possibly absent, or branded).
fn is_list_type(ty: &FieldType) -> bool {
    match ty {
        FieldType::Composite(Composite::List { .. }) => true,
        FieldType::Composite(Composite::MaybeAbsent { of } | Composite::Branded { of, .. }) => is_list_type(of),
        _ => false,
    }
}

/// `isEmptyWriteValue`.
fn is_empty_write_value(value: &Js) -> bool {
    match value {
        Js::Undefined | Js::Null => true,
        Js::String(s) => s.is_empty(),
        Js::Array(list) => list.items().is_empty(),
        _ => false,
    }
}

/// `isEmptyFieldValue`: an empty string is a value here.
fn is_empty_field_value(value: &Js) -> bool {
    match value {
        Js::Undefined | Js::Null => true,
        Js::Array(list) => list.items().is_empty(),
        _ => false,
    }
}

/// `toFieldArray`.
fn to_field_array(value: &Js) -> Vec<Js> {
    match value {
        Js::Undefined | Js::Null => Vec::new(),
        Js::Array(list) => list.items().clone(),
        other => vec![other.clone()],
    }
}

/// run.ts's `deepEqual`. Two values that hold themselves differently send
/// the TypeScript's recursion round the same pair again until its stack runs
/// out: the pair seen again is that RangeError.
pub(crate) fn deep_equal(a: &Js, b: &Js) -> Result<bool, Failure> {
    deep_equal_within(a, b, &mut Vec::new())
}

fn deep_equal_within(a: &Js, b: &Js, pairs: &mut Vec<(*const (), *const ())>) -> Result<bool, Failure> {
    // Identity first, as JavaScript's `===`.
    if js::strict_equals(a, b) {
        return Ok(true);
    }
    let pair: (*const (), *const ()) = match (a, b) {
        (Js::Array(x), Js::Array(y)) => (Rc::as_ptr(x).cast(), Rc::as_ptr(y).cast()),
        (Js::Object(x), Js::Object(y)) => (Rc::as_ptr(x).cast(), Rc::as_ptr(y).cast()),
        _ => return Ok(false),
    };
    if pairs.contains(&pair) {
        let thrown = js::stack_overflow();
        return Err(Failure::Engine { class: crate::eval::ErrorClass::RangeError, message: thrown.message });
    }
    pairs.push(pair);
    let equal = crate::deep::walking(|| -> Result<bool, Failure> {
        Ok(match (a, b) {
            (Js::Array(x), Js::Array(y)) => {
                let (x, y) = (x.items().clone(), y.items().clone());
                let mut equal = x.len() == y.len();
                for (p, q) in x.iter().zip(y.iter()) {
                    if !equal {
                        break;
                    }
                    equal = deep_equal_within(p, q, pairs)?;
                }
                equal
            }
            (Js::Object(x), Js::Object(y)) => {
                // `b[k]`, read up its prototype chain.
                let mut equal = x.entries().len() == y.entries().len();
                for (k, v) in x.entries() {
                    if !equal {
                        break;
                    }
                    equal = deep_equal_within(v, &js::object_property(y, k), pairs)?;
                }
                equal
            }
            _ => false,
        })
    })?;
    pairs.pop();
    Ok(equal)
}

/// `discriminatedHandleType`: the variant a discriminated write's own body
/// named, when it names one that mints a position.
/// The record type `written` (a record type or a collection a write
/// targets) is, as the schema declares it: what the program reads the
/// record written there as.
pub(crate) fn position_type<'s>(schema: Option<&'s InstanceSchema>, written: &str) -> Result<Option<&'s str>, Failure> {
    let Some(schema) = schema else { return Ok(None) };
    match crate::stamp::stamped(schema, written) {
        crate::stamp::Stamped::Key(key) => Ok(Some(key)),
        crate::stamp::Stamped::NoType => Ok(schema.collections.get(written).map(|c| c.target.as_str())),
        crate::stamp::Stamped::Ambiguous(ambiguous) => Err(ambiguous.failure()),
    }
}

pub(crate) fn discriminated_handle_type(schema: Option<&InstanceSchema>, record_type: &str, fields: &Js) -> Result<Option<String>, Failure> {
    let Some(schema) = schema else { return Ok(None) };
    let record_type = crate::stamp::stamp_key(Some(schema), record_type)?;
    let shape = schema
        .writable_roots
        .0
        .get(&record_type)
        .or_else(|| schema.create_shapes.as_ref().and_then(|c| c.0.get(&record_type)));
    let Some(discriminated) = shape.and_then(|shape| shape.discriminated.as_ref()) else { return Ok(None) };
    let Js::String(value) = unique::get(fields, &discriminated.discriminant) else { return Ok(None) };
    let position = discriminated.variants.0.get(value.as_str()).and_then(|variant| variant.position.clone());
    Ok(position.filter(|position| schema.positions.0.contains_key(position)))
}

/// A write's explicit type, written along an edge of a described schema.
struct Along<'a> {
    schema: &'a movement_parser::catalog::types::InstanceSchema,
    edge: &'a movement_parser::catalog::types::EdgeSchema,
    explicit: &'a str,
}

/// The key a write's explicit type stands for in `graph`, program text read
/// along its edge by the checker's own rule (`written_type_along`): a name
/// that stands for no type is left as written.
fn explicit_type_along(graph: &InstanceBinding, along: Along<'_>) -> Result<String, Stop> {
    let Along { schema, edge, explicit } = along;
    match movement_checker::types::position::written_type_along(schema, edge, explicit) {
        TypeName::Stands(key) => Ok(key),
        TypeName::Unknown => Ok(explicit.to_string()),
        // The check refuses the program first; a run handed it anyway stops.
        TypeName::Ambiguous(ambiguity) => Err(thrown(Failure::engine("MOVENG_RUNTIME", ambiguity.message(schema, &graph.name)))),
    }
}

/// `inferLinkedSurfaceType`: the key of the type a write along `edge_name`
/// off a `parent_type` record in `graph` creates. A written `explicit` type
/// is program text, read along the edge by the checker's own rule.
pub(crate) fn infer_linked_type(
    graph: &InstanceBinding,
    parent_type: &str,
    edge_name: &str,
    explicit: Option<&str>,
    root_name: &str,
    verb: Verb,
) -> Result<String, Stop> {
    let keyword = match verb {
        Verb::Write => "write",
        Verb::Match => "match",
    };
    let (creates, written) = if verb == Verb::Write { ("write creates", "written") } else { ("match finds", "found") };
    let schema = graph.schema.as_ref();
    let parent_key = crate::stamp::stamp_key(schema, parent_type).map_err(thrown)?;
    let edge = schema.and_then(|s| {
        s.positions.0.get(&parent_key).and_then(|p| p.edges.0.get(edge_name)).or_else(|| {
            s.writable_roots
                .0
                .get(&parent_key)
                .or_else(|| s.create_shapes.as_ref().and_then(|c| c.0.get(&parent_key)))
                .and_then(|w| w.edges.as_ref())
                .and_then(|e| e.0.get(edge_name))
        })
    });
    if edge.is_some_and(|e| e.polymorphic == Some(true)) && explicit.is_none() {
        return Err(thrown(Failure::engine(
            "MOVENG_RUNTIME",
            format!("'{edge_name}' is polymorphic — say which type this {creates}: {keyword} …-[:{edge_name}]-><type> {{ … }}"),
        )));
    }
    if let Some(explicit) = explicit {
        // An edge the schema does not describe leaves the name as written.
        let Some((schema, edge)) = schema.zip(edge) else { return Ok(explicit.to_string()) };
        return explicit_type_along(graph, Along { schema, edge, explicit });
    }
    if let Some(edge) = edge {
        return Ok(edge.target.clone());
    }
    Err(thrown(Failure::engine(
        "MOVENG_RUNTIME",
        format!(
            "cannot infer the {written} type for edge '{edge_name}' from '{root_name}' (a {parent_type} handle) — name it explicitly: {keyword} …-[:{edge_name}]-><type> {{ … }}"
        ),
    )))
}

/// `describeBinding`, for the kinds this engine binds.
pub fn describe_binding(binding: &Binding) -> String {
    let described = match binding {
        Binding::Value(_) => "a value binding",
        Binding::Event => "the movement parameter (the event position)",
        Binding::Instance(_) => "a constructed adapter instance",
        Binding::Opaque { .. } => "an import",
        Binding::Movement(_) => "a movement declaration",
        Binding::Shape(_) => "a shape declaration",
        Binding::Plugin(_) => "a plugin",
        Binding::Handle(_) => "a write handle",
        Binding::Node(_) => "a synthesised node",
        Binding::Landed(_) => "a traversed source record",
        Binding::Positions(_) => "a block's returned records",
        Binding::Tuple(_) => "a combinator receipt",
        Binding::Closure(_) => "a closure",
        Binding::Extracted { root: true, .. } => "an extract result",
        Binding::Extracted { root: false, .. } => "an extracted entity",
        Binding::ShapePosition(_) => "an in-memory shape position",
        Binding::Resource(_) => "a resource",
    };
    described.to_string()
}

/// `referencedIdentifiers`: the names a field's text reads — backticked
/// segments (field names) blanked out, a name after a dot skipped — each
/// once, in the order first read.
fn referenced_identifiers(raw: &str) -> Vec<String> {
    let mut without_fields = String::new();
    let mut quoted = false;
    for c in raw.chars() {
        match c {
            '`' if !quoted => quoted = true,
            '`' => {
                quoted = false;
                without_fields.push(' ');
            }
            _ if quoted => {}
            c => without_fields.push(c),
        }
    }
    // An unclosed backtick stays text, as the regex leaves it.
    if quoted {
        let tail = raw.rfind('`').map_or("", |at| &raw[at..]);
        without_fields.push_str(tail);
    }
    let chars: Vec<char> = without_fields.chars().collect();
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut names: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !word(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && word(chars[i]) {
            i += 1;
        }
        let token: String = chars[start..i].iter().collect();
        let after_dot = start > 0 && chars[start - 1] == '.';
        if !after_dot && !token.chars().next().is_some_and(|c| c.is_ascii_digit()) && !names.contains(&token) {
            names.push(token);
        }
    }
    names
}

/// `spellName`: bare when an ASCII identifier, backticked otherwise.
/// What a linked write's path walks: one edge (and the WHERE on it, when
/// the author narrowed it), more, or nothing a probe reads. Admission
/// (crate::admit) and the write read the same probe.
pub(crate) enum EdgeShape {
    One { edge: String, where_: Option<TargetWhere> },
    MultiHop,
    Invalid(String),
}

/// A WHERE on a write's or a match's target edge (run.ts `TargetWhere`): it
/// narrows the identity shortlist, each candidate read as the record it is,
/// the hop's alias naming it.
#[derive(Debug, Clone)]
pub(crate) struct TargetWhere {
    pub alias: Option<String>,
    pub filter: Expression,
}

pub(crate) fn edge_shape(path: &ast::PathHead) -> EdgeShape {
    let root = match &path.root {
        Some(PathRoot::Name { name }) => spell_name(name),
        Some(PathRoot::Expression { .. }) => "__movement_expression_root__".into(),
        None => String::new(),
    };
    let probe = format!("{root}{}.`__movement_engine_probe__`", path.hops_raw);
    let expr = match movement_parser::expr::parse_expression(&probe) {
        Ok(tree) => match movement_parser::lowering::lower_expression(&tree, &probe) {
            Ok(expr) => expr,
            Err(e) => return EdgeShape::Invalid(format!("{e:?}")),
        },
        Err(e) => return EdgeShape::Invalid(format!("{e:?}")),
    };
    match &expr {
        Expression::Traverse { steps, .. } if steps.len() == 1 => match &steps[0] {
            TraversalStep::Edge(step) => EdgeShape::One {
                edge: step.edge_type_id.clone(),
                where_: step.expression_filter.as_deref().map(|filter| TargetWhere { alias: step.alias.clone(), filter: filter.clone() }),
            },
            _ => EdgeShape::MultiHop,
        },
        _ => EdgeShape::MultiHop,
    }
}

/// `readEmissionField`: the field as extracted, cited by its own origin,
/// which every read shares.
pub(crate) fn emission_field(emission: &crate::extract::emission::Emission, field: &str) -> Result<Evaluated, EvalError> {
    let value = crate::record::project_object(&emission.fields, field);
    let trail = emission.origin_of(field).map_or_else(Trail::default, |id| Trail { origins: vec![id], direct: Some(id) });
    Ok(Evaluated { value, prov: Prov::Built(trail) })
}

/// `spellName`: bare when an ASCII identifier, backticked otherwise.
pub fn spell_name(name: &str) -> String {
    let mut chars = name.chars();
    let ident = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if ident { name.to_string() } else { format!("`{name}`") }
}

/// `unquoteConstructionArg`.
pub(crate) fn unquote_construction_arg(raw: &str) -> String {
    let t = js::trim(raw);
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        return t[1..t.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\");
    }
    t.to_string()
}

/// A value evaluated in the scratch scope its slot's nested calls were
/// bound in, its trail read there: the caller resolves a trail in its own
/// scope, where no `#nested` name exists. A name bound with no trail is the
/// caller's own (every nested binding carries one), so it stays a name.
fn out_of(evaluated: Evaluated, scratch: &Scope) -> Evaluated {
    match &evaluated.prov {
        Prov::Binding(name) => match crate::eval::Names::value(scratch, name).and_then(|b| b.trail) {
            Some(trail) => Evaluated { prov: Prov::Built(trail), ..evaluated },
            None => evaluated,
        },
        Prov::Built(_) => evaluated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A run an arrival on `crm`'s root `Company` fired, its landing named
    /// `Name: "Osprey Ltd"`, writing `body`; the crm reads a record back as
    /// `current` answers, when it lists `readRecord`. Its `done`, and every
    /// adapter method it called.
    fn landed_write(body: &str, current: Json, lists_read_record: bool) -> (Json, Vec<String>) {
        let source = format!("import {{ crm }} from adapters\n\ncrm0 = connect crm\n\nfunction sync(c: <crm0-[:Company]->>) {{\n{body}}}\n\nlisten to crm0-[:Company]-> fire sync\n");
        let catalog = json!({ "adapters": { "crm": { "constructionArgs": [], "schemas": { "": {
            "positions": { "Company": { "properties": { "id": "text", "Name": "text" }, "edges": {} } },
            "collections": { "Company": { "target": "Company" } },
            "writableRoots": {},
        } } } }, "credentials": {}, "plugins": {} });
        let landing = crate::env::object_of(vec![
            ("recordId", Js::str("company-1")),
            ("recordType", Js::str("Company")),
            ("fields", crate::env::object_of(vec![("id", Js::str("company-1")), ("Name", Js::str("Osprey Ltd"))])),
        ]);
        let arrival = crate::env::object_of(vec![("adapterType", Js::str("crm")), ("edge", Js::str("Company")), ("landing", landing)]);
        let event = crate::env::object_of(vec![("pipelineInputId", Js::str("p")), ("adapterType", Js::str("crm")), ("triggerType", Js::str("arrival")), ("arrival", arrival)]);
        let input = json!({
            "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
            "now": "2026-10-31T12:00:00.000Z", "movementName": "sync", "event": crate::env::encode_plain(&event), "catalog": catalog,
        });
        let methods = if lists_read_record { json!(["describe", "readRecord", "updateRecord", "getFieldValue"]) } else { json!(["describe", "updateRecord", "getFieldValue"]) };
        let called = std::cell::RefCell::new(Vec::new());
        let serve = |request: &crate::executor::PendingRequest| match (request.family, request.method.as_str()) {
            ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
            ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "crm", "methods": methods } }),
            ("control.cancel", _) => json!({ "value": false }),
            ("locks", "acquire") => json!({ "value": { "token": "k1" } }),
            ("locks", "release") | ("trace", "append") => json!({}),
            ("adapters", "call") => {
                let method = request.args["method"].as_str().unwrap().to_string();
                called.borrow_mut().push(method.clone());
                let result = match method.as_str() {
                    "describe" => json!({ "typeId": "Company", "displayName": "Company", "fields": [
                        { "fieldId": "id", "displayName": "id", "kind": "string", "writable": false, "required": false },
                        { "fieldId": "Name", "displayName": "Name", "kind": "string", "writable": true, "required": true },
                    ], "references": [] }),
                    "readRecord" => current.clone(),
                    "updateRecord" => json!({ "adapterType": "crm", "externalId": "company-1", "recordType": "Company", "data": { "Name": "changed" } }),
                    other => panic!("unexpected adapter method {other}"),
                };
                json!({ "value": { "result": crate::env::encode_plain(&crate::env::js_of_json(&result)) } })
            }
            other => panic!("unexpected {other:?}"),
        };
        let mut segment = crate::begin(&input.to_string()).unwrap();
        let mut step = segment.start().unwrap();
        let mut outstanding = std::collections::VecDeque::new();
        let done = loop {
            crate::assert_written_as_through_value(&step);
            match step {
                crate::executor::Step::Done(done) => break done,
                crate::executor::Step::Pending(pending) => {
                    outstanding.extend(pending);
                    let request = outstanding.pop_front().expect("a request to answer");
                    let answer = crate::read_answer(&serve(&request).to_string()).unwrap();
                    step = segment.answer(request.id, answer).unwrap();
                }
            }
        };
        (done, called.into_inner())
    }

    /// The loop breaker's other half: a write that would change nothing is
    /// never sent, so a two-way sync's echo writes nothing and its chain
    /// ends. The record is read back first (the module lists `readRecord`),
    /// and the write is settled `noop`.
    #[test]
    fn an_update_whose_fields_match_is_not_sent() {
        let (done, called) = landed_write("  write c { Name: \"Osprey Ltd\" }\n", json!({ "id": "company-1", "Name": "Osprey Ltd" }), true);
        assert_eq!(called, ["describe", "readRecord"], "{done}");
        let Ok(Js::Array(writes)) = crate::env::decode(&done["result"]["writes"]) else { panic!("its writes: {done}") };
        let outcomes: Vec<String> = writes.items().iter().map(|w| unique::get(w, "outcome").to_js_string()).collect();
        assert_eq!(outcomes, ["noop"], "{done}");
        let (done, called) = landed_write("  write c { Name: \"Osprey Ltd\" }\n", json!({ "id": "company-1", "Name": "Osprey" }), true);
        assert_eq!(called, ["describe", "readRecord", "updateRecord"], "a field that differs is sent: {done}");
    }

    /// Without `readRecord` the engine cannot tell a write changes nothing,
    /// so every write is sent, however the record stands.
    #[test]
    fn an_update_to_a_module_that_cannot_read_a_record_back_is_always_sent() {
        let (done, called) = landed_write("  write c { Name: \"Osprey Ltd\" }\n", json!({ "id": "company-1", "Name": "Osprey Ltd" }), false);
        assert_eq!(called, ["describe", "updateRecord"], "{done}");
        let Ok(Js::Array(writes)) = crate::env::decode(&done["result"]["writes"]) else { panic!("its writes: {done}") };
        let outcomes: Vec<String> = writes.items().iter().map(|w| unique::get(w, "outcome").to_js_string()).collect();
        assert_ne!(outcomes, ["noop"], "{done}");
    }

    #[test]
    fn the_judge_picks_only_by_the_place_of_a_candidate_offered() {
        assert_eq!(judged_index(&json!({ "index": 1 }), 2), Ok(Some(1)));
        assert_eq!(judged_index(&json!({ "index": 0.0 }), 2), Ok(Some(0)));
        for none in [json!({ "index": null }), json!({})] {
            assert_eq!(judged_index(&none, 2), Ok(None), "{none}");
        }
        assert_eq!(judged_index(&json!({ "index": 2 }), 2), Err("the judge answered candidate 2, which was not offered (2 were, numbered from 0)".into()));
        for wrong in [json!(-1), json!(0.5), json!("1")] {
            assert_eq!(judged_index(&json!({ "index": wrong }), 2), Err(format!("the judge answered {wrong}, which is not a candidate's number")));
        }
    }

    #[test]
    fn a_judge_that_was_unavailable_picks_none_and_its_long_message_is_cut_on_a_whole_character() {
        assert_eq!(judge_verdict(&json!({ "index": 0, "judgeUnavailable": "asleep" }), 2), (None, Some("asleep".into())));
        assert_eq!(judge_verdict(&json!({ "index": 1 }), 2), (Some(1), None));
        let whole = "a".repeat(JUDGE_MESSAGE_BYTES);
        assert_eq!(judge_message(&whole), whole);
        // `é` is two bytes, its second the first past the limit.
        let long = format!("{}é{}", "a".repeat(JUDGE_MESSAGE_BYTES - 1), "b".repeat(5000));
        assert_eq!(judge_message(&long), format!("{}… [cut from {} bytes]", "a".repeat(JUDGE_MESSAGE_BYTES - 1), long.len()));
        let (_, why) = judge_verdict(&json!({ "index": "x".repeat(5000) }), 2);
        assert!(why.is_some_and(|why| why.len() < 2 * JUDGE_MESSAGE_BYTES));
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn two_deep_values_are_compared_without_ending_the_process() {
        use crate::deep::testing::{nested_lists, on_a_small_stack};
        let (same, different) = on_a_small_stack(|| {
            let leaf = |n: f64| nested_lists(Js::Number(n));
            (deep_equal(&leaf(1.0), &leaf(1.0)).unwrap(), deep_equal(&leaf(1.0), &leaf(2.0)).unwrap())
        });
        assert!(same);
        assert!(!different);
    }

    #[test]
    fn a_value_that_holds_itself_equals_no_acyclic_value_of_its_shape() {
        let held = Js::array(vec![Js::Number(1.0)]);
        let Js::Array(list) = &held else { unreachable!() };
        list.push(held.clone());
        let plain = Js::array(vec![Js::Number(1.0), Js::Null]);
        assert!(!deep_equal(&plain, &held).unwrap());
        assert!(!deep_equal(&held, &plain).unwrap());
        assert!(deep_equal(&held, &held.clone()).unwrap(), "the same list, by identity");
    }

    #[test]
    fn two_values_that_hold_themselves_end_as_the_recursion_does() {
        let held = |n: f64| {
            let list = Js::array(vec![Js::Number(n)]);
            let Js::Array(cells) = &list else { unreachable!() };
            cells.push(list.clone());
            list
        };
        let Err(Failure::Engine { class, message }) = deep_equal(&held(1.0), &held(1.0)) else { panic!("a RangeError") };
        assert_eq!((class, message.as_str()), (crate::eval::ErrorClass::RangeError, "Maximum call stack size exceeded"));
        assert!(!deep_equal(&held(1.0), &held(2.0)).unwrap(), "unequal before the circle closes");
    }
}
