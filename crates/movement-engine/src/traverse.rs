//! Traversal blocks over adapter edges: run.ts `interpretBlock` and the
//! adapter-edge branch of its head walk (`headIterationsFrom` →
//! `walkSourceHeadPaths`), for a head of one hop rooted at a constructed
//! instance, a write's handle or the event:
//!
//! ```text
//! graph-[c:company WHERE `stage` == "Seed" ORDER BY `revenue` DESC LIMIT 2]-> {
//!   write graph-[:note]-> { text: c.`name` }
//! }
//! ```
//!
//! 1. the head's graph: the instance resolved as a source (once per
//!    instance, `instanceSourceRead`) from its meta position; a handle's own
//!    graph from its record; the event's source from the seeded position;
//! 2. the hop's fetch (`hop_pushdown`, closed over the scope by
//!    `closed_over`): its pure WHERE with the leaves
//!    the scope already holds as scalars swapped in, its ORDER BY when the
//!    key is a bare field, its LIMIT when the sort goes with it
//!    (crate::order_limit);
//! 3. the fetch: `getRelated` through the read wrapper (kg.ts
//!    `surfaceReadAdapter`: the origin stamped with its natural type, each
//!    landing with its target's), or, for an instance that streams,
//!    `iterateRelatedPage` page by page, each page's records filtered before
//!    the next is asked for (`iterateRelatedPages`, its repeated-cursor guard
//!    and page bound included);
//! 4. per landed record: the narrowed member gate (`hopMemberGate`), then
//!    the WHERE, decided as `hopFilterKeeps` decides it (a pure WHERE a
//!    conjunct at a time, each leaf read once; any other through the
//!    evaluator), the hop's alias naming the record;
//! 5. ORDER BY / LIMIT over what was kept (`apply_hop_order_limit`), each key
//!    read off its record;
//! 6. the body once per landing, in order, at the iteration's address
//!    (`s1.i0.s0`), in a scope of its own holding the alias.
//!
//! Bodies run sequentially, as the TypeScript's do, a nested block's at
//! `…i<j>.s<k>.i<m>…`. A body may not park or suspend (admission refuses it):
//! nothing here joins parked iterations. A body that fails fails the run
//! where it stands: the iterations before it keep their writes, the rest
//! never run.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use movement_parser::ast::{PathHead, PathRoot, TraversalBlock};
use movement_parser::catalog::types::{EdgeCapability, FieldType, InstanceSchema, Scalar};
use movement_parser::lowering::expression::{EdgeDirection, EdgeStep, Expression, FilterOperator, TraversalStep};
use serde_json::Value as Json;

use crate::address::Address;
use crate::bindings::{Binding, Handle, InstanceBinding, Landed, Scope};
use crate::carried::{Carried, FieldReads};
use crate::env::{self, OriginsOnce, Trail};
use crate::eval::{ErrorClass, EvalError, Evaluated, Prov};
use crate::executor::join_all;
use crate::host::{self, Instance, ResolveAdapter, Role};
use crate::js::{self, Js};
use crate::order_limit::{self, Substitution};
use movement_checker::families::walks::Sent;
use crate::extract::emission::Emission;
use crate::listen_walk::StopAt;
use crate::run::{Failure, Flow, Run, Scoped, Stop};
use crate::trace::TraceEntry;
use crate::unique::get;
use crate::write::spell_name;

/// A path a head walked so far: each hop's alias with its record, and where it landed.
type PathSoFar = (Vec<(String, Binding)>, Rc<Landed>);

/// What a walk carries along beside its hops: where it counts the pages its
/// fetches read, what the program around it reads off the records it lands
/// on (crate::carried), and the one count of the records it holds.
#[derive(Clone, Copy)]
pub(crate) struct Walking<'w> {
    pub(crate) pages: &'w Cell<usize>,
    pub(crate) reads: &'w FieldReads,
    /// The records the walk holds now, across its start records and its
    /// hops: those it keeps for its next hop and for its result. One count
    /// for the walk statement, held to `max_collection_items` as each record
    /// is kept.
    pub(crate) held: &'w Cell<usize>,
}

/// What an EXISTS asks of its last hop's records as each page arrives: the
/// first its member gate, the hop's WHERE and the EXISTS' own WHERE keep
/// settles it true, and no page past it is asked for.
pub(crate) struct Deciding<'d> {
    pub(crate) gate: Option<&'d (MemberGate, Rc<Read>)>,
    /// The scope the hop's WHERE reads in.
    pub(crate) at: &'d Rc<Scope>,
    /// The EXISTS' own WHERE, read in `scope` with the aliases the path crossed.
    pub(crate) where_: Option<&'d Expression>,
    pub(crate) scope: &'d Rc<Scope>,
    pub(crate) aliases: &'d [(String, Binding)],
}

/// One hop of an EXISTS: the records it reached, whether one of them settled
/// the EXISTS true as it was read, and the failure of a list its module cut,
/// which stands only if nothing settles the EXISTS true.
pub(crate) struct Stepped {
    pub(crate) reached: Vec<Binding>,
    pub(crate) found: bool,
    pub(crate) cut: Option<Failure>,
}

/// The scope a path's next hop reads in: the walk's scope with the alias of
/// every hop the path crossed, each naming that path's own record.
pub(crate) fn path_scope(scope: &Rc<Scope>, aliases: &[(String, Binding)]) -> Rc<Scope> {
    if aliases.is_empty() {
        return scope.clone();
    }
    let at = scope.child();
    for (alias, binding) in aliases {
        at.declare(alias.clone(), binding.clone());
    }
    at
}

/// Whether the hop's WHERE or ORDER BY reads one of `aliases`, the hops a
/// path crossed before it, anywhere inside (a walk it reads included).
pub(crate) fn reads_aliases(step: &EdgeStep, aliases: &[(String, Binding)]) -> bool {
    if aliases.is_empty() {
        return false;
    }
    let crossed = |name: &str| aliases.iter().any(|(alias, _)| alias == name);
    [step.expression_filter.as_deref(), step.cardinality.as_ref().and_then(|c| c.order_by.as_deref())]
        .into_iter()
        .flatten()
        .any(|read| reads_name(read, &crossed))
}

/// Whether `expr` reads a name `wanted` admits as a record: bare, or as the
/// root of a dotted read or a walk, the hops of a walk inside it included.
fn reads_name(expr: &Expression, wanted: &dyn Fn(&str) -> bool) -> bool {
    let own = match expr {
        Expression::AliasRef { name }
        | Expression::Property { property_type_id: name, field_only: false }
        | Expression::EdgeProperty { property_type_id: name, field_only: false } => Some(name.as_str()),
        Expression::Traverse { alias_root: Some(root), .. } => Some(root.as_str()),
        _ => None,
    };
    let hops = match expr {
        Expression::Exists { steps, .. } => steps.as_slice(),
        _ => &[],
    };
    own.is_some_and(wanted)
        || movement_checker::families::values::sub_expressions(expr).into_iter().any(|inner| reads_name(inner, wanted))
        || hops.iter().any(|hop| match hop {
            TraversalStep::Edge(step) => step.expression_filter.as_deref().is_some_and(|filter| reads_name(filter, wanted)),
            _ => false,
        })
}

/// The most pages one traversal walks (adapter.ts `MAX_RELATED_PAGES`).
const MAX_RELATED_PAGES: usize = 10_000;

/// A graph a walk reads through (expression.ts `SourceRead`): the instance,
/// what the read wrapper needs to name its positions, and what the instance
/// said it can do.
#[derive(Debug, Clone)]
pub struct Read {
    pub instance: Instance,
    /// The live adapter's own `adapterType`.
    pub adapter_type: String,
    /// The system the read is of, which a record read through it carries
    /// out of the scope that connected it: what a write on the record acts
    /// through, and the name its origins cite. Two connections to one
    /// system (adapter, credential, construction) share one read.
    pub graph: Rc<InstanceBinding>,
    /// The movement parameter's declared position, which names a typeless
    /// event root (the event's source only).
    pub start_surface_type: Option<String>,
    /// `runtimeCapabilities().traversal.incoming`.
    pub incoming: bool,
    /// `runtimeCapabilities().traversal.edgeProperties`.
    pub edge_properties: bool,
    /// The instance streams a traversal (`methods` lists `iterateRelated`),
    /// which the engine walks a page at a time.
    pub streams: bool,
    /// The adapter itself, not the surface-read wrapper over it: a field read
    /// hands it the position as it is (an awaited landing's, run.ts
    /// `declareAwaitResult`).
    pub raw: bool,
}

impl Read {
    /// What `adapters.resolve` answered, as a read.
    pub fn of_resolved(resolved: &Json, instance: Instance, graph: Rc<InstanceBinding>, start_surface_type: Option<String>) -> Read {
        let traversal = resolved.get("capabilities").and_then(|c| c.get("traversal"));
        let flag = |name: &str| traversal.and_then(|t| t.get(name)).and_then(Json::as_bool) == Some(true);
        Read {
            streams: instance.has("iterateRelated"),
            adapter_type: resolved.get("adapterType").and_then(Json::as_str).unwrap_or(&graph.adapter_slug).to_string(),
            instance,
            graph,
            start_surface_type,
            incoming: flag("incoming"),
            edge_properties: flag("edgeProperties"),
            raw: false,
        }
    }
}

// ── Positions, as translation_graph/types.ts reads and makes them ──

pub(crate) fn record_type(position: &Js) -> Option<String> {
    match get(position, "recordType") {
        Js::String(text) => Some(text.into_string()),
        _ => None,
    }
}

pub(crate) fn is_stable(position: &Js) -> bool {
    matches!(get(&get(position, "identity"), "kind"), Js::String(kind) if kind == "stable")
}

/// The type a walk off `start` reads it as: its own stamp, else the type
/// the movement's parameter declares (a typeless event root).
pub(crate) fn surface_type(start: &Js, read: &Read) -> Option<String> {
    record_type(start).or_else(|| read.start_surface_type.clone())
}

/// `positionRecordId`.
pub(crate) fn record_id(position: &Js) -> Js {
    if is_stable(position) { get(&get(position, "identity"), "recordId") } else { Js::Undefined }
}

/// `positionData`.
pub(crate) fn position_data(position: &Js) -> Js {
    get(&get(position, "identity"), "data")
}

/// A landed record as a field read hands it to its system: under the type
/// the program reads it as (the read wrapper's stamp), unless read raw.
fn read_surface(landed: &Landed) -> Js {
    let read = &landed.read;
    landed.surface(|position| {
        if read.raw {
            return position.clone();
        }
        let natural = record_type(position).or_else(|| read.start_surface_type.clone());
        restamp(position, natural.as_deref(), &read.adapter_type)
    })
}

/// The fields a program can read of `landed`, by name, from the data its
/// system answered with it: each field its type declares readable, at the id
/// its module keys it by (`field_ids`). Nothing else its system sent is
/// kept. None where the schema declares no fields of its type; the stamp
/// function's failure where its stamp is a name two types show.
pub(crate) fn declared_fields(landed: &Landed) -> Result<Option<Js>, Failure> {
    let Some(schema) = landed.read.graph.schema.as_ref() else { return Ok(None) };
    let read_as = match landed.declared_record() {
        Some(declared) => Some(declared),
        None => record_type(&read_surface(landed)).map(|stamp| crate::stamp::stamp_key(Some(schema), &stamp)).transpose()?,
    };
    let Some(declared) = read_as.and_then(|read_as| schema.positions.get(&read_as)) else { return Ok(None) };
    if declared.undescribed == Some(true) || declared.pending == Some(true) {
        return Ok(None);
    }
    let data = position_data(&landed.position());
    let mut fields = js::JsObject::new();
    for (name, ty) in declared.properties.iter() {
        let id = declared.field_ids.as_ref().and_then(|ids| ids.get(name)).filter(|id| !matches!(get(&data, id), Js::Undefined));
        let value = get(&data, id.unwrap_or(name));
        let value = if landed.could_not_read(name) { value } else { as_declared(Some(schema), Some(ty), value) };
        if !matches!(value, Js::Undefined) {
            fields.set(name.clone(), value);
        }
    }
    Ok(Some(Js::object(fields)))
}

/// A field's value as its declared type promises it: a list not marked
/// possibly absent is never absent to the checker (which refuses a null
/// test on it), so a cell its module left out or answered null is the empty
/// list. A module may well leave one out (Airtable leaves out an empty cell,
/// and fills it from a schema it may hold stale). So is such a list at any
/// depth the checker reads on with `.`: a field of a held record
/// (`x.Extra.Items`), of a held record in a list's members, of one that may
/// be absent where it is there. Every other value is as answered.
pub(crate) fn as_declared(schema: Option<&InstanceSchema>, declared: Option<&FieldType>, value: Js) -> Js {
    match declared {
        Some(ty) => filled(schema, ty, &value).unwrap_or(value),
        None => value,
    }
}

/// `value` with what `ty` promises filled in; None where nothing is. A
/// listen's judge fills an arrival's records by it too
/// (crate::listen_judge `as_declared_fields`).
pub(crate) fn filled(schema: Option<&InstanceSchema>, ty: &FieldType, value: &Js) -> Option<Js> {
    use movement_parser::catalog::types::{Composite, PositionRef};
    let FieldType::Composite(composite) = ty else { return None };
    match composite {
        Composite::Branded { of, .. } => filled(schema, of, value),
        Composite::MaybeAbsent { of } if !value.is_nullish() => filled(schema, of, value),
        Composite::List { of, .. } => match value {
            _ if value.is_nullish() => Some(Js::array(Vec::new())),
            Js::Array(items) => {
                let items = items.items();
                let members: Vec<Option<Js>> = items.iter().map(|item| filled(schema, of, item)).collect();
                members.iter().any(Option::is_some).then(|| Js::array(members.into_iter().zip(items.iter()).map(|(member, item)| member.unwrap_or_else(|| item.clone())).collect()))
            }
            _ => None,
        },
        Composite::Record { position: Some(PositionRef::Position { position }) } => {
            let (Js::Object(record), Some(declared)) = (value, schema?.positions.get(position)) else { return None };
            let mut out: Option<js::JsObject> = None;
            for (name, field) in declared.properties.iter() {
                let current = record.get(name).cloned().unwrap_or(Js::Undefined);
                if let Some(value) = filled(schema, field, &current) {
                    out.get_or_insert_with(|| js::JsObject::clone_of(record)).set(name.clone(), value);
                }
            }
            out.map(Js::object)
        }
        _ => None,
    }
}

/// Where a walk off a write's handle starts: the record it wrote, read as
/// the record type it was written as (a collection's target).
fn handle_start(handle: &Handle, read: Rc<Read>) -> Result<Landed, Failure> {
    let start = stable_position(handle.record().get("adapterType"), Js::str(handle.target_type.clone()), handle.record().get("externalId"), handle.record().get("resultData"));
    let landed = Landed::new(start, None, read);
    landed.declare(crate::write::position_type(landed.read.graph.schema.as_ref(), &handle.target_type)?.map(str::to_string));
    Ok(landed)
}

pub(crate) fn stable_position(adapter_type: Js, record_type: Js, record_id: Js, data: Js) -> Js {
    env::object_of(vec![
        ("adapterType", adapter_type),
        ("recordType", record_type),
        ("identity", env::object_of(vec![("kind", Js::str("stable")), ("recordId", record_id), ("data", data)])),
    ])
}

fn unstable_position(adapter_type: Js, record_type: Js, data: Js) -> Js {
    env::object_of(vec![
        ("adapterType", adapter_type),
        ("recordType", record_type),
        ("identity", env::object_of(vec![("kind", Js::str("unstable")), ("data", data)])),
    ])
}

/// `makeMetaPosition`: the schema root of an adapter.
pub(crate) fn meta_position(adapter_slug: &str) -> Js {
    meta_position_of(Js::str(adapter_slug))
}

/// `makeMetaPosition` of a slug as a binding holds it.
pub(crate) fn meta_position_of(adapter_slug: Js) -> Js {
    unstable_position(adapter_slug, Js::str("meta"), Js::Undefined)
}

/// The read wrapper's `restamp`: the position under a natural type, its
/// inline data kept; the very position when there is no type to give it or
/// it already has that one.
fn restamp(position: &Js, natural: Option<&str>, adapter_type: &str) -> Js {
    let Some(natural) = natural else { return position.clone() };
    if record_type(position).as_deref() == Some(natural) {
        return position.clone();
    }
    let id = record_id(position);
    let data = position_data(position);
    if is_stable(position) && !matches!(id, Js::Undefined) {
        return stable_position(Js::str(adapter_type), Js::str(natural), id, data);
    }
    unstable_position(Js::str(adapter_type), Js::str(natural), data)
}

/// kg.ts `stampedPositionName`: the adapter's own stamp, where the schema
/// knows it as a position. The stamp itself, never the key it names: it is
/// what goes back to the module. A stamp two types show stops the run.
fn stamped_position_name(schema: Option<&InstanceSchema>, position: &Js) -> Result<Option<String>, Failure> {
    let (Some(schema), Some(concrete)) = (schema, record_type(position)) else { return Ok(None) };
    match crate::stamp::stamped(schema, &concrete) {
        crate::stamp::Stamped::Key(_) => Ok(Some(concrete)),
        crate::stamp::Stamped::NoType => Ok(None),
        crate::stamp::Stamped::Ambiguous(ambiguous) => Err(ambiguous.failure()),
    }
}

/// `spellPathHead`, for a head rooted at a name.
pub fn spell_path_head(head: &PathHead) -> String {
    let root = match &head.root {
        Some(PathRoot::Name { name }) => spell_name(name),
        Some(PathRoot::Expression { expr }) => expr.raw.clone(),
        None => String::new(),
    };
    format!("{root}{}", head.hops_raw)
}

/// The head's hop chain, probe-parsed (`probeHead`): the one edge hop it
/// walks.
pub(crate) fn head_step(head: &PathHead) -> Result<EdgeStep, String> {
    let root = match &head.root {
        Some(PathRoot::Name { name }) => spell_name(name),
        Some(PathRoot::Expression { .. }) => "__movement_expression_root__".into(),
        None => String::new(),
    };
    let probe = format!("{root}{}.`__movement_engine_probe__`", head.hops_raw);
    let tree = movement_parser::expr::parse_expression(&probe).map_err(|e| format!("{e:?}"))?;
    match movement_parser::lowering::lower_expression(&tree, &probe).map_err(|e| format!("{e:?}"))? {
        Expression::Traverse { mut steps, .. } if steps.len() == 1 => match steps.remove(0) {
            TraversalStep::Edge(step) => Ok(step),
            _ => Err("a hop that is not an edge".into()),
        },
        _ => Err("a head that is not one hop".into()),
    }
}

/// `hopAliasNamesOf`: the names a fan-out's iteration binds from its head —
/// a `_resources` hop's alias and every hop's alias, as the head's text
/// spells them (no I/O).
pub(crate) fn head_aliases(head: &PathHead) -> Vec<String> {
    let mut names: Vec<String> = resources_alias(&head.hops_raw).into_iter().collect();
    let root = match &head.root {
        Some(PathRoot::Name { name }) => spell_name(name),
        Some(PathRoot::Expression { .. }) => EXPRESSION_ROOT_PROBE.into(),
        None => String::new(),
    };
    let probe = format!("{root}{}.`__movement_engine_probe__`", head.hops_raw);
    let lowered = movement_parser::expr::parse_expression(&probe).ok().and_then(|tree| movement_parser::lowering::lower_expression(&tree, &probe).ok());
    if let Some(Expression::Traverse { steps, .. }) = lowered {
        for step in steps {
            if let TraversalStep::Edge(EdgeStep { alias: Some(alias), .. }) = step
                && !names.contains(&alias)
            {
                names.push(alias);
            }
        }
    }
    names
}

/// `RESOURCES_HEAD_ALIAS`: the alias of a head's leading `_resources` (or
/// `#resources`) hop, `-[f:_resources …]->`.
pub(crate) fn resources_alias(hops_raw: &str) -> Option<String> {
    let rest = hops_raw.trim_start().strip_prefix("-[")?.trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
    let (alias, rest) = rest.split_at(end);
    if alias.is_empty() || alias.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix("_resources").or_else(|| rest.strip_prefix("#resources"))?;
    // `\b`: the word ends there.
    (!rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')).then(|| alias.to_string())
}

/// `RESOURCES_REFERENCE_FIELD_ID`: the reserved reference a record's
/// resources are related through.
const RESOURCES_REFERENCE_FIELD_ID: &str = "_resources";

/// `_resources` off an adapter's record,
/// the TypeScript's message byte for byte.
const RESOURCES_RETIRED: &str =
    "'-[:_resources]->' is read only off an extraction's result — walk the edge the record's system declares to its files";

/// One iteration per resource, the hop's alias naming it.
fn resource_paths(resources: Vec<Js>, alias: Option<&str>) -> Paths {
    resources
        .into_iter()
        .map(|resource| {
            let landing = Binding::Resource(Rc::new(resource));
            let aliases = alias.iter().map(|alias| (alias.to_string(), landing.clone())).collect();
            (aliases, landing)
        })
        .collect()
}

/// What a head walk yields: each iteration's aliases and its landing.
pub(crate) type Paths = Vec<(Vec<(String, Binding)>, Binding)>;

/// `EXPRESSION_ROOT_PROBE`: what an expression root reads as in the probe.
pub(crate) const EXPRESSION_ROOT_PROBE: &str = "__movement_expression_root__";

/// What a head probe-parses as (`probeHead`).
pub(crate) enum Probe {
    /// A traversal: its hops.
    Walk(Vec<TraversalStep>),
    /// `-[f:_resources …]->`: the position's resource bundle, the hop's
    /// alias read off its text (`RESOURCES_HEAD_ALIAS`) and its WHERE.
    Resources { alias: Option<String>, filter: Option<Box<Expression>> },
    /// Anything else.
    Other,
}

impl Probe {
    fn steps(&self) -> Option<&[TraversalStep]> {
        match self {
            Probe::Walk(steps) => Some(steps),
            _ => None,
        }
    }
}

/// `probeHead` with `extraSteps` appended.
pub(crate) fn head_probe(root: &str, hops_raw: &str, extra: &[TraversalStep]) -> Result<Probe, Failure> {
    let probe = format!("{root}{hops_raw}.`__movement_engine_probe__`");
    let invalid = |e: String| Failure::engine("MOVENG_RUNTIME", format!("invalid block head (the checker should have caught this): {e}"));
    let tree = movement_parser::expr::parse_expression(&probe).map_err(|e| invalid(format!("{e:?}")))?;
    // Every lowering refusal is a `BridgeError`, which `probeHead` rewraps
    // by its message.
    let probed = match movement_parser::lowering::lower_expression(&tree, &probe).map_err(|e| invalid(e.message))? {
        Expression::Traverse { mut steps, .. } => {
            steps.extend(extra.iter().cloned());
            Probe::Walk(steps)
        }
        // The lowering writes no structured `filter` (the formula grammar's).
        Expression::ResourceTraverse { expression_filter, .. } => Probe::Resources { alias: resources_alias(hops_raw), filter: expression_filter },
        _ => Probe::Other,
    };
    if !extra.is_empty() && !matches!(probed, Probe::Walk(_)) {
        return Err(Failure::unsupported("continuing a walk past a head that is not a traversal", ""));
    }
    Ok(probed)
}

/// A walk's iterations under the aliases bound on the
/// way in.
fn continue_under(outer: Vec<(String, Binding)>, iterations: Paths) -> Paths {
    iterations
        .into_iter()
        .map(|(inner, landing)| {
            let mut aliases = outer.clone();
            aliases.extend(inner);
            (aliases, landing)
        })
        .collect()
}

/// `scopeOf`: what a position-scoped evaluation over a landing reads.
pub(crate) fn scoped_at(landing: &Binding) -> Scoped {
    match landing {
        Binding::Landed(landed) => Scoped::Landed(landed.clone()),
        Binding::Extracted { emission, .. } => Scoped::Emission(emission.clone()),
        other => Scoped::Binding(other.clone()),
    }
}

/// The member a narrowed polymorphic hop is about (`hopSelection`): the
/// type its records carry, and the hop's declared target.
pub(crate) struct MemberGate {
    member_type: String,
    declared_target: String,
    /// The hop's WHERE with the tests that select the member (a written pin,
    /// or a part the host's narrowing names) moved first, where they are not first already: what a record not stamped as
    /// the member is tested by. The checker types the alias as the member for
    /// the whole WHERE, so a record of another member must fail the selecting
    /// test before any other part reads it as the member.
    selecting_first: Option<Expression>,
}

/// `hopMemberGate`: a record of another member than the one a WHERE
/// narrowed the hop to is not a match. The edge is the one declared on the
/// type the walk reads `origin` as.
pub(crate) fn member_gate(step: &EdgeStep, origin: &Landed) -> Result<Option<MemberGate>, Failure> {
    let (Some(filter), Some(schema)) = (step.expression_filter.as_deref(), origin.read.graph.schema.as_ref()) else { return Ok(None) };
    let declared = origin
        .read_as()?
        .and_then(|from| schema.positions.get(&from)?.edges.get(&step.edge_type_id).map(|e| e.target.clone()))
        .or_else(|| schema.collections.get(&step.edge_type_id).map(|c| c.target.clone()));
    Ok(declared.and_then(|declared| selection(filter, schema, declared)))
}

/// The member the hop's WHERE selects of the edge's `declared` target, by
/// the rule the checker typed it by (movement-checker
/// `pinned_member::selected_member`), where the member type its records
/// carry is known.
fn selection(filter: &Expression, schema: &InstanceSchema, declared: String) -> Option<MemberGate> {
    let (selected, tests) = movement_checker::types::pinned_member::selected_by(schema, &declared, filter)?;
    let member = selected.member?;
    // A host may name any part as deciding the member; only a pure test of
    // the record's own fields is moved first, so the move cannot step along
    // an edge or call a function the WHERE as written would not reach.
    let tests: Vec<&Expression> = tests.into_iter().filter(|test| crate::filter::pure_leaf_keys(test).is_some()).collect();
    Some(MemberGate { member_type: member, declared_target: declared, selecting_first: selecting_first(filter, &tests) })
}

/// `filter`'s top level AND with `tests`, conjuncts of it, first; None where
/// they lead it already (or there are none). For a pure filter a top level
/// AND is the same test in any order; only what is read before a false part
/// changes.
fn selecting_first(filter: &Expression, tests: &[&Expression]) -> Option<Expression> {
    let conjuncts = crate::unique::and_conjuncts(filter);
    let is_test = |conjunct: &&Expression| tests.iter().any(|test| std::ptr::eq(*test, *conjunct));
    if conjuncts.iter().take(tests.len()).all(is_test) {
        return None;
    }
    let (first, rest): (Vec<&Expression>, Vec<&Expression>) = conjuncts.into_iter().partition(is_test);
    let operands = first.into_iter().chain(rest).cloned().collect();
    Some(Expression::Logical { op: movement_parser::lowering::expression::LogicalOp::And, operands })
}

impl MemberGate {
    /// The WHERE `written` a record the hop reached is tested by, None where
    /// the gate drops it: a record stamped as another member is dropped; one
    /// stamped as the member is tested as written; one with no stamp, or
    /// stamped as the type the edge lands on, is tested with the selecting
    /// tests first. Where no test selects (a host's narrowing of a WHERE that
    /// writes no pin), such a record is tested as written. One stamped with a
    /// name two types show stops the run: it is none of these.
    pub(crate) fn where_for<'w>(&'w self, schema: Option<&InstanceSchema>, landed: &Js, written: &'w Expression) -> Result<Option<&'w Expression>, Failure> {
        let not_known = || Some(self.selecting_first.as_ref().unwrap_or(written));
        let stamped = stamped_position_name(schema, landed)?.map(|stamp| crate::stamp::stamp_key(schema, &stamp)).transpose()?;
        Ok(match stamped {
            None => not_known(),
            Some(stamped) if stamped == self.declared_target => not_known(),
            Some(stamped) if stamped == self.member_type => Some(written),
            Some(_) => None,
        })
    }
}

/// Whether the source applies the whole of the WHERE a hop off `from`
/// sends it, the scope's values put in (`substitutions`), by what the
/// catalog declares of the edge on the type the walk reads `from` as and of
/// its landing, as the checker's gate reads it (movement-checker walks.rs
/// `source_applies_where`): an edge the catalog does not describe declares
/// nothing it filters by, so the engine filters, and limits.
fn source_applies_where(from: &Landed, step: &EdgeStep, where_: &Expression, substitutions: &[Substitution<'_>]) -> Result<bool, Failure> {
    let Some((schema, capability, target)) = declared_edge(from, step)? else { return Ok(false) };
    let held = |leaf: &Expression| {
        substitutions.iter().find(|s| std::ptr::eq(s.leaf, leaf)).map(|s| match s.value {
            Js::Array(_) => Sent::List,
            _ => Sent::Value,
        })
    };
    Ok(movement_checker::families::walks::source_applies_where(capability, where_, schema.positions.get(target), &held))
}

/// What the catalog declares of the edge a hop crosses off `from`: the
/// collection off a system's root, else the edge on the type `from` is read
/// as. Its schema, its capability and the type it lands on.
type DeclaredEdge<'s> = (&'s InstanceSchema, Option<&'s EdgeCapability>, &'s str);

fn declared_edge<'s>(from: &'s Landed, step: &EdgeStep) -> Result<Option<DeclaredEdge<'s>>, Failure> {
    let Some(schema) = from.read.graph.schema.as_ref() else { return Ok(None) };
    let declared = match record_type(&from.position()) {
        Some(meta) if meta == "meta" => schema.collections.get(&step.edge_type_id).map(|c| (c.capability.as_ref(), c.target.as_str())),
        _ => from.read_as()?.and_then(|type_| schema.positions.get(&type_)?.edges.get(&step.edge_type_id).map(|e| (e.capability.as_ref(), e.target.as_str()))),
    };
    Ok(declared.map(|(capability, target)| (schema, capability, target)))
}

/// How many records a fetch the engine limits may keep before it pages no
/// further, the walk's answer unchanged (its LIMIT, a stop point of N), or
/// None where it reads every page. All of these must hold:
///
/// - the module pages (`paged`), so the engine sees each page;
/// - the LIMIT is a finite number of zero or more, whether or not it was
///   sent: a module that honours it ends its own pages, and one that pages
///   on regardless is filtered by the engine page by page, whose first N
///   kept are what the cut after reading everything answers;
/// - the first N records the WHERE keeps, in the order the module pages
///   them, are the N the engine would answer after reading everything. With
///   no ORDER BY the engine keeps the module's order. With one, it must name
///   the edge's declared natural order, field and direction
///   (`pages_in_walk_order`), over a field the module and the engine order
///   alike (`ordered_alike`).
/// - the edge declares no count (`holds`): the check that fails a run on a
///   second record (`edge_count::enforce`) must see every record.
fn early_stop(from: &Landed, step: &EdgeStep, paged: bool) -> Result<Option<usize>, Failure> {
    let Some(limit) = step.cardinality.as_ref().and_then(|cardinality| cardinality.limit) else { return Ok(None) };
    let limit = limit.0;
    if !paged || !(limit.is_finite() && limit >= 0.0) {
        return Ok(None);
    }
    if crate::edge_count::declared(from.read.graph.schema.as_ref(), from.read_as()?.as_deref(), step).is_some() {
        return Ok(None);
    }
    Ok((pages_in_walk_order(from, step)? && ordered_alike(from, step)?).then_some(limit as usize))
}

/// Whether the module pages the records in the walk's own order, so that
/// its first records are the walk's first: the walk states no ORDER BY, or
/// the edge's declared natural order, field and direction, whatever the
/// field's type (the checker's `module_applies_order`).
fn pages_in_walk_order(from: &Landed, step: &EdgeStep) -> Result<bool, Failure> {
    let Some(cardinality) = step.cardinality.as_ref() else { return Ok(true) };
    let Some(key) = cardinality.order_by.as_deref() else { return Ok(true) };
    let capability = declared_edge(from, step)?.and_then(|(_, capability, _)| capability);
    Ok(movement_checker::families::walks::module_applies_order(capability, key, cardinality.order_direction))
}

/// Whether the engine sorts the walk's ORDER BY field as the module does, so
/// that stopping early answers what reading everything answers: no ORDER BY,
/// or a number that is never absent (the engine puts an empty key last
/// whatever the direction). Never text: a vendor may sort text by rules the
/// engine does not share. Never a date: the engine compares one as text, a
/// module by instant, and the two disagree on `…:00.5Z` against `…:00Z`.
/// A list the module cut has no other order to agree with, so its test is
/// `pages_in_walk_order` alone.
fn ordered_alike(from: &Landed, step: &EdgeStep) -> Result<bool, Failure> {
    let Some(cardinality) = step.cardinality.as_ref() else { return Ok(true) };
    let Some(field) = order_limit::order_key_property(cardinality.order_by.as_deref()) else { return Ok(cardinality.order_by.is_none()) };
    let Some((schema, _, target)) = declared_edge(from, step)? else { return Ok(false) };
    Ok(schema.positions.get(target).and_then(|position| position.properties.get(field)).is_some_and(|ty| matches!(ty, FieldType::Scalar(Scalar::Number))))
}

/// Whether a walk the module cut at its own ceiling is still the walk the
/// program asked for: it states a LIMIT that `kept` records reach (`first`
/// and `only` state no limit, as neither bounds the walk), and the module
/// paged in the walk's order, so the records before the cut hold the first.
fn cut_answers(from: &Landed, step: &EdgeStep, kept: usize) -> Result<bool, Failure> {
    Ok(limit_met(step.cardinality.as_ref().and_then(|c| c.limit).map(|limit| limit.0), kept) && pages_in_walk_order(from, step)?)
}

/// Whether `kept` records reach a LIMIT: a finite number of zero or more,
/// as `early_stop` holds it. The grammar writes a LIMIT as digits, so
/// nothing else reaches here from a program; a lowered walk from elsewhere
/// that carries one is no LIMIT, and a cut walk does not pass by it.
fn limit_met(limit: Option<f64>, kept: usize) -> bool {
    limit.is_some_and(|limit| limit.is_finite() && limit >= 0.0 && kept as f64 >= limit)
}

/// The failure of a walk its module cut at its own ceiling (`cut_answers`
/// says when).
fn walk_cut(from: &Landed, step: &EdgeStep, read: &Read) -> Failure {
    let unsorted = match pages_in_walk_order(from, step) {
        Ok(true) => "",
        Ok(false) => " The module cut the list before the engine could sort it by the walk's ORDER BY: narrow the WHERE until the records fit under the ceiling.",
        Err(failure) => return failure,
    };
    Failure::engine(
        "MOVENG_WALK_CUT",
        format!(
            "The walk over '{}' stopped at \"{}\"'s own ceiling, and there were more records than it answered. Add a LIMIT to take only the first records, narrow the WHERE, or raise the module's ceiling setting (its README names it).{unsorted}",
            step.edge_type_id, read.adapter_type
        ),
    )
}

/// What one fetch kept, and whether the module cut the list it answered
/// (its last page said `more`).
struct Kept {
    records: Vec<Rc<Landed>>,
    cut: bool,
}

/// One hop's records off a module that streams them, a page at a time
/// (host_adapter.ts `iterateRelated` over `iterateRelatedPage`): through no
/// read wrapper, as its Proxy forwards the stream untouched. Every walk
/// over such a module reads through it (a block's head, an expression's
/// walk, an EXISTS), so the module's word that it cut the list is read
/// wherever a walk can be cut.
struct Pages<'p> {
    start: &'p Js,
    args: Vec<(&'p str, Js)>,
    cursor: Option<Js>,
    /// The pages asked for so far.
    asked: usize,
    /// The last page had no next cursor.
    ended: bool,
    /// The last page said the module stopped at its own ceiling (`more`):
    /// the walk is short of what its system holds.
    cut: bool,
}

impl<'p> Pages<'p> {
    fn new(start: &'p Js, args: Vec<(&'p str, Js)>) -> Pages<'p> {
        Pages { start, args, cursor: None, asked: 0, ended: false, cut: false }
    }
}

/// The read wrapper's `landedSurfaceType`: what a hop off a typed position
/// lands on — the declared edge's target outgoing (none for a union
/// target), the type declaring the edge incoming.
fn landed_surface_type(schema: Option<&InstanceSchema>, from: Option<&str>, edge: &str, direction: EdgeDirection) -> Option<String> {
    let schema = schema?;
    let from = from?;
    match direction {
        EdgeDirection::Outgoing => {
            let target = schema.positions.get(from)?.edges.get(edge)?.target.clone();
            (!schema.unions.as_ref().is_some_and(|u| u.contains_key(&target))).then_some(target)
        }
        EdgeDirection::Incoming => {
            schema.positions.iter().find(|(_, p)| p.edges.get(edge).is_some_and(|e| e.target == from)).map(|(name, _)| name.clone())
        }
    }
}

fn direction_text(direction: EdgeDirection) -> &'static str {
    match direction {
        EdgeDirection::Outgoing => "outgoing",
        EdgeDirection::Incoming => "incoming",
    }
}

fn list_items(value: &Js) -> Result<Vec<Js>, Failure> {
    match value {
        Js::Array(list) => Ok(list.items().clone()),
        other => Err(Failure::engine("MOVENG_RUNTIME", format!("a traversal answered {} where a list of records was due", other.type_of()))),
    }
}

impl Run<'_> {
    /// `interpretBlock` for a block whose head walks one hop; bound
    /// (`x = … { return … }`), the iterations' returned values are `x`.
    pub(crate) async fn block(&self, block: &TraversalBlock, binding_name: Option<&str>, scope: &Rc<Scope>, at: &Address, path: &str) -> Result<Flow, Stop> {
        let entry = self.entry_at(&format!("{path}/block/head")).await?;
        let read = Cell::new(0);
        let reads = self.body_reads.of(&block.span, &block.body);
        let iterations = self.head_iterations_counting(&block.head, scope, Walking { pages: &read, reads: &reads, held: &Cell::new(0) }).await?;
        // Under a recording option only: without one the trace is as it was.
        let pages = Some(read.get()).filter(|pages| *pages > 0 && self.recorder.level().is_some());
        if entry.is_some() {
            let landed: Vec<Binding> = iterations.iter().flat_map(|(aliases, landing)| aliases.iter().map(|(_, landed)| landed.clone()).chain([landing.clone()])).collect();
            self.enter(entry, &landed).await?;
        }
        // Recorded, the walk says how many of its iterations the trace
        // follows, and (at `values`) what those landed on.
        let recorded = self.placed_here().then(|| iterations.len().min(self.recorder.max_iterations()));
        let landed = self.values_here().map(|recorder| iterations.iter().take(recorder.max_iterations()).filter_map(|(_, landing)| recorder.value(landing)).collect::<Vec<_>>()).filter(|landed| self.recorder.admit(&landed.iter().collect::<Vec<_>>()));
        self.trace(TraceEntry::Block { root: spell_path_head(&block.head), positions: iterations.len(), recorded, landed, pages });
        let body = format!("{path}/block/body");
        let mut returned: Vec<Binding> = Vec::new();
        let mut finished: Vec<(usize, Binding)> = Vec::new();
        let mut parked = 0;
        for (index, (aliases, _)) in iterations.into_iter().enumerate() {
            // Per-landing isolation: an iteration's bindings never reach the
            // next, and the only way a value leaves one is its `return`,
            // which an unbound block has nowhere to put.
            let iteration = scope.child();
            for (alias, landed) in aliases {
                // Recorded, each name the head binds is set in the
                // iteration's own scope, as an assignment is.
                self.record_within(&at.iter(index), |recorder| TraceEntry::Assign { name: alias.clone(), value: recorder.admitted(recorder.value(&landed)) });
                // Every alias of a walk is declared where its head starts,
                // as the checker opens the walk's landing scope.
                iteration.declare_at(alias, landed, Some(crate::bindings::Declared::at(iteration.written_in(), block.head.span.start)));
            }
            let flow = match self.body(&block.body, &iteration, &at.iter(index), &body, 0).await {
                // A parked iteration keeps its leaf (at its `i j`) but does
                // not halt the fan-out: the next runs its own prefix and
                // parks at its own.
                Err(Stop::Parked(_)) => {
                    parked += 1;
                    continue;
                }
                // A match inside found nothing: this iteration skips, the
                // next runs.
                Err(Stop::EndedQuietly) => continue,
                other => other?,
            };
            // The one way a value leaves an iteration is its `return`.
            if let Flow::Returned = flow
                && let Some(value) = iteration.resolve_own(crate::run::RETURN_SLOT)
            {
                returned.push(value.clone());
                finished.push((index, value));
            }
        }
        if let Some(name) = binding_name {
            scope.declare(name, self.block_value(returned).map_err(Stop::Thrown)?);
        }
        // An iteration parked: the fan-out is a pending join at its own
        // address, what the finished ones returned kept at its frame.
        if parked > 0 {
            let frame = at.encode();
            for (index, value) in &finished {
                let exports = env::object_of(vec![(crate::run::RETURN_SLOT, crate::park::serialize_alone(self, value).map_err(Stop::Thrown)?)]);
                self.persist_branch_export(&frame, &at.iter(*index).encode(), *index as i64, &exports).await?;
            }
            self.record_join(&frame, parked).await?;
            return Err(Stop::Parked(frame));
        }
        Ok(Flow::FellThrough)
    }

    /// `resolveHeadIterations`: each iteration's aliases and the record it
    /// landed on. The root is a name in scope, or an expression bound as
    /// `x = <expression>` binds it (`bindSlotValue`).
    pub(crate) async fn head_iterations(&self, head: &PathHead, scope: &Rc<Scope>) -> Result<Paths, Stop> {
        // Only a node literal's walk comes here, and it belongs to no block.
        self.head_iterations_counting(head, scope, Walking { pages: &Cell::new(0), reads: &FieldReads::default(), held: &Cell::new(0) }).await
    }

    /// `head_iterations`, adding to `walking.pages` each page its fetches
    /// read. The count belongs to the caller's one head, never to the run:
    /// walks that run at the same time each keep their own.
    pub(crate) async fn head_iterations_counting(&self, head: &PathHead, scope: &Rc<Scope>, walking: Walking<'_>) -> Result<Paths, Stop> {
        let probe_root = match &head.root {
            Some(PathRoot::Name { name }) => spell_name(name),
            Some(PathRoot::Expression { .. }) => EXPRESSION_ROOT_PROBE.into(),
            None => String::new(),
        };
        let prepared = self.prepared.head(head, &probe_root).map_err(Stop::Thrown)?;
        let (probe, span) = (&*prepared.probe, &prepared.span);
        let (binding, root) = match &head.root {
            Some(PathRoot::Name { name }) => (scope.resolve(name), spell_name(name)),
            Some(PathRoot::Expression { expr }) => (Some(self.bind_slot_binding_counting(expr, scope, walking.pages).await?), expr.raw.clone()),
            None => return Err(Stop::Thrown(Failure::unsupported("rootless block heads (relative traversal)", "root the head at a named binding"))),
        };
        let binding = binding
            .ok_or_else(|| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'{root}' is not in scope — the checker should have caught this"))))?;
        self.head_iterations_from(binding, &root, probe, scope, span, walking).await
    }

    /// `headIterationsFrom`: the head's hops off one root — each of a
    /// block's returned records, each record a value holds, an extraction's
    /// entities under the edges, a node's arrow plane, a kept walk run on, or
    /// the records an adapter walk lands on; a `_resources` hop, the
    /// resources an extraction read or a source record's bundle.
    pub(crate) fn head_iterations_from<'s>(
        &'s self,
        binding: Binding,
        root: &'s str,
        probe: &'s Probe,
        scope: &'s Rc<Scope>,
        span: &'s Js,
        walking: Walking<'s>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Paths, Stop>> + 's>> {
        Box::pin(async move {
            let steps = probe.steps();
            let over = |what: String| Stop::Thrown(Failure::unsupported(&format!("this block head over {what}"), ""));
            match binding {
                // The hops off each returned record, concatenated.
                Binding::Positions(landings) => {
                    let mut iterations = Vec::new();
                    for landing in landings {
                        iterations.extend(self.head_iterations_from(landing, root, probe, scope, span, walking).await?);
                    }
                    Ok(iterations)
                }
                // `deals-[c:company]-> { … }`: the extract's own entities under
                // those edges, in hand; no host is asked.
                // `deal-[f:_resources]-> { … }`: the content the extraction
                // read, as it stamped it on the entity (no readback).
                Binding::Extracted { emission, .. } if let Probe::Resources { alias, filter } = probe => {
                    let resources = self.filter_resources(emission.resources.clone(), filter.as_deref(), scope, span).await?;
                    Ok(resource_paths(resources, alias.as_deref()))
                }
                extracted @ Binding::Extracted { .. } => {
                    let Some(steps) = steps else { return Err(over("an extract result".into())) };
                    self.extract_paths(extracted, steps, scope, span).await.map_err(Stop::Thrown)
                }
                // `d-[f:_resources]-> { … }` off a record an extraction call
                // found: the content that call read, as it stamped it on the
                // record.
                Binding::Node(node) if let Probe::Resources { alias, filter } = probe => {
                    let resources = node.borrow().resources.clone();
                    let resources = self.filter_resources(resources, filter.as_deref(), scope, span).await?;
                    Ok(resource_paths(resources, alias.as_deref()))
                }
                // `d-[c:company]-> { … }`: the node's arrow plane.
                node @ Binding::Node(_) => {
                    let Some(steps) = steps else { return Err(over(crate::record::describe(&node))) };
                    self.walk_node_plane(vec![(Vec::new(), node)], steps, scope, span, walking).await
                }
                // `found = MAP(pieces, …)`: a value holding records, each the
                // root of the same hops, in the list's order.
                Binding::Value(value) => {
                    let list = matches!(value.value, Js::Array(_));
                    let members = match &value.value {
                        Js::Array(items) => items.items().clone(),
                        other => vec![other.clone()],
                    };
                    let mut iterations = Vec::new();
                    for member in members {
                        let Some(position) = crate::record::binding_of(&member) else {
                            let held = if list { format!("one of the values in '{root}' is") } else { format!("'{root}' is") };
                            return Err(Stop::Thrown(Failure::engine(
                                "MOVENG_RUNTIME",
                                format!(
                                    "{held} {}, and a hop walks from a POSITION — there is nothing here to hop from. A block head starts at a record, an extraction's result, or a list of them ('MAP(pieces, (p) => {{ return extract … }})').",
                                    describe_head_value(&member)
                                ),
                            )));
                        };
                        iterations.extend(self.head_iterations_from(position, root, probe, scope, span, walking).await?);
                    }
                    Ok(iterations)
                }
                // `org-[w:@old]-> { … }`: the record before `org`'s write,
                // which the handle holds itself (no system has the edge): one
                // iteration, or none when the write created the record. Hops
                // past it walk on from that record, as a head rooted there
                // would (`oldEdgeHeadIterations`).
                Binding::Handle(handle) if steps.is_some_and(crate::reading::starts_with_old_edge) => {
                    let Some([TraversalStep::Edge(step), rest @ ..]) = steps else { unreachable!("the head starts with -[:@old]->") };
                    let Some(old) = Handle::old_landings(&handle).into_iter().next() else { return Ok(Vec::new()) };
                    if !self.hop_keeps_binding(step, &old, scope, span).await.map_err(Stop::Thrown)? {
                        return Ok(Vec::new());
                    }
                    let aliases: Vec<(String, Binding)> = step.alias.iter().map(|alias| (alias.clone(), old.clone())).collect();
                    if rest.is_empty() {
                        return Ok(vec![(aliases, old)]);
                    }
                    let rest = Probe::Walk(rest.to_vec());
                    let onward = self.head_iterations_from(old, root, &rest, &path_scope(scope, &aliases), span, walking).await?;
                    Ok(onward
                        .into_iter()
                        .map(|(bindings, landing)| {
                            let mut merged = aliases.clone();
                            for (name, binding) in bindings {
                                match merged.iter_mut().find(|(n, _)| *n == name) {
                                    Some(slot) => slot.1 = binding,
                                    None => merged.push((name, binding)),
                                }
                            }
                            (merged, landing)
                        })
                        .collect())
                }
                // `msg-[f:_resources]-> { … }`: `_resources` is an
                // extraction's source content and nothing else's (the checker
                // refuses the hop, MOV_RESOURCES_NOT_EXTRACTED); a program
                // that slipped past it fails before the host is asked.
                Binding::Event | Binding::Landed(_) if matches!(probe, Probe::Resources { .. }) => {
                    Err(Stop::Thrown(Failure::engine("MOVENG_UNSUPPORTED", RESOURCES_RETIRED.to_string())))
                }
                binding @ (Binding::Instance(_) | Binding::Handle(_) | Binding::Event | Binding::Landed(_)) => {
                    let Some(steps) = steps else { return Err(over(crate::record::describe(&binding))) };
                    let start = self.head_start(&binding, root).await.map_err(Stop::Thrown)?;
                    self.source_head_paths(start, steps, scope, span, walking).await.map_err(Stop::Thrown)
                }
                other => Err(Stop::Thrown(Failure::unsupported(&format!("block heads rooted at '{root}' (a {} binding)", crate::record::kind_of(&other)), ""))),
            }
        })
    }

    /// `filterResources`: the WHERE evaluated over each resource, with the
    /// resource current (`currentResource`), the ones it holds for kept.
    async fn filter_resources(&self, resources: Vec<Js>, filter: Option<&Expression>, scope: &Rc<Scope>, span: &Js) -> Result<Vec<Js>, Stop> {
        let Some(filter) = filter else { return Ok(resources) };
        let mut kept = Vec::new();
        for resource in resources {
            if self.evaluate_over_resource(filter, scope, Some(span.clone()), &resource).await?.value.truthy() {
                kept.push(resource);
            }
        }
        Ok(kept)
    }

    /// `walkSourceHeadPaths`: each hop off every path the hop before it
    /// reached, in order (breadth first, as the TypeScript asks), each hop's
    /// alias naming its own level's record on its path.
    pub(crate) async fn source_head_paths(&self, start: Rc<Landed>, steps: &[TraversalStep], scope: &Rc<Scope>, span: &Js, walking: Walking<'_>) -> Result<Paths, Failure> {
        let read = start.read.clone();
        let reads = walking.reads.with_steps(steps);
        let walking = Walking { reads: &reads, ..walking };
        let mut paths: Vec<PathSoFar> = vec![(Vec::new(), start)];
        for step in steps {
            let TraversalStep::Edge(step) = step else {
                return Err(Failure::unsupported(&format!("'{}' hops in a block head over the source graph", step_type(step)), ""));
            };
            if step.direction == EdgeDirection::Incoming && !read.incoming {
                return Err(Failure::unsupported(
                    &format!("incoming block-head hops ('{}')", step.edge_type_id),
                    &format!("source adapter '{}' cannot traverse incoming edges", read.adapter_type),
                ));
            }
            paths = self.hop_paths(&paths, step, &read, read.streams, scope, span, walking).await?;
            if paths.is_empty() {
                return Ok(Vec::new());
            }
        }
        Ok(paths.into_iter().map(|(aliases, landed)| (aliases, Binding::Landed(landed))).collect())
    }

    /// One hop off every path a walk reached: each path's fetch, WHERE and
    /// ORDER BY in that path's own scope (the hops it crossed named), the
    /// hop's alias naming each record it keeps. The pushdown is closed over
    /// the walk's scope once for the hop, and again for a path only where the
    /// hop reads a hop that path crossed.
    async fn hop_paths(&self, paths: &[PathSoFar], step: &EdgeStep, read: &Rc<Read>, paged: bool, scope: &Rc<Scope>, span: &Js, walking: Walking<'_>) -> Result<Vec<PathSoFar>, Failure> {
        let mut shared: Option<Vec<(String, Js)>> = None;
        let mut next = Vec::new();
        for (aliases, cursor) in paths {
            let at = path_scope(scope, aliases);
            let pushdown = if reads_aliases(step, aliases) {
                self.pushdown_args(cursor, step, read, &at, walking.reads, span).await?
            } else if let Some(pushdown) = &shared {
                pushdown.clone()
            } else {
                let pushdown = self.pushdown_args(cursor, step, read, &at, walking.reads, span).await?;
                shared = Some(pushdown.clone());
                pushdown
            };
            let stop_at = early_stop(cursor, step, paged)?.map(StopAt::records);
            let (kept, read_pages, cut) = self.fetch(cursor, step, read, Fetch { pushdown: &pushdown, paged, stop_at, held: walking.held }, &at, span).await?;
            walking.pages.set(walking.pages.get() + read_pages);
            let fetched = kept.len();
            let ordered = self.ordered(Kept { records: kept, cut }, step, &at, span).await?;
            // What the path's LIMIT dropped the walk no longer holds.
            walking.held.set(walking.held.get() - (fetched - ordered.len()));
            for landed in ordered {
                let mut aliases = aliases.clone();
                if let Some(alias) = &step.alias {
                    aliases.push((alias.clone(), Binding::Landed(landed.clone())));
                }
                next.push((aliases, landed));
            }
        }
        Ok(next)
    }

    /// `walkNodePlane`: each hop crosses one edge of a synthesised node,
    /// fanning out over its landings, path by path; past a source record the
    /// source's own walker takes the rest.
    pub(crate) fn walk_node_plane<'s>(
        &'s self,
        paths: Paths,
        steps: &'s [TraversalStep],
        scope: &'s Rc<Scope>,
        span: &'s Js,
        walking: Walking<'s>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Paths, Stop>> + 's>> {
        Box::pin(async move {
            let Some((first, rest)) = steps.split_first() else { return Ok(paths) };
            let TraversalStep::Edge(step) = first else {
                return Err(Stop::Thrown(Failure::unsupported(&format!("'{}' hops over a synthesised node", step_type(first)), "")));
            };
            let mut reached = Vec::new();
            for (aliases, binding) in paths {
                // The hops this path crossed name its own records to the
                // hops after them.
                let at = path_scope(scope, &aliases);
                let landings = match &binding {
                    Binding::Landed(landed) => {
                        let onward = self.source_head_paths(landed.clone(), steps, &at, span, walking).await.map_err(Stop::Thrown)?;
                        reached.extend(continue_under(aliases, onward));
                        continue;
                    }
                    Binding::Node(node) => node.borrow().landings(&step.edge_type_id),
                    other => {
                        return Err(Stop::Thrown(Failure::unsupported(
                            &format!("hopping past a '{}' landing that is {}", step.edge_type_id, crate::record::describe(other)),
                            "traverse the edge into a block and walk on from the landing there",
                        )));
                    }
                };
                let kept = self.keep_in_memory_hop(landings, step, &at, span).await.map_err(Stop::Thrown)?;
                let next = kept
                    .into_iter()
                    .map(|landing| {
                        let mut aliases = aliases.clone();
                        if let Some(alias) = &step.alias {
                            aliases.push((alias.clone(), landing.clone()));
                        }
                        (aliases, landing)
                    })
                    .collect();
                reached.extend(self.walk_node_plane(next, rest, scope, span, walking).await?);
            }
            Ok(reached)
        })
    }

    /// The extraction's paths: every hop an edge's children, kept by the
    /// hop (`keepInMemoryHop`) in the scope of the hops its path crossed,
    /// each hop's alias binding its own level's entity.
    async fn extract_paths(&self, root: Binding, steps: &[TraversalStep], scope: &Rc<Scope>, span: &Js) -> Result<Paths, Failure> {
        let mut paths: Paths = vec![(Vec::new(), root)];
        for step in steps {
            let TraversalStep::Edge(step) = step else {
                return Err(Failure::unsupported(&format!("'{}' hops in a block head over an extract result", step_type(step)), ""));
            };
            let mut next = Vec::new();
            for (aliases, binding) in &paths {
                let Binding::Extracted { emission, .. } = binding else { unreachable!("an extraction's paths hold its entities") };
                let children = emission.children_of(&step.edge_type_id).iter().map(|child| Binding::Extracted { emission: child.clone(), root: false, id: crate::bindings::Identity::new() }).collect();
                for landing in self.keep_in_memory_hop(children, step, &path_scope(scope, aliases), span).await? {
                    let mut aliases = aliases.clone();
                    if let Some(alias) = &step.alias {
                        aliases.push((alias.clone(), landing.clone()));
                    }
                    next.push((aliases, landing));
                }
            }
            paths = next;
        }
        Ok(paths)
    }

    /// `walkExtractSteps`: hops down an extraction's result, each to the
    /// children under that edge the hop keeps (`keepInMemoryHop`), in the
    /// scope of the hops its path crossed.
    pub(crate) async fn walk_extract(&self, root: &Rc<Emission>, steps: &[TraversalStep], name: &str, scope: &Rc<Scope>, span: &Js) -> Result<Vec<Rc<Emission>>, Failure> {
        /// Each entity reached, with the aliases of the hops its path crossed.
        type Reached = Vec<(Vec<(String, Binding)>, Rc<Emission>)>;
        let mut current: Reached = vec![(Vec::new(), root.clone())];
        for step in steps {
            let TraversalStep::Edge(step) = step else {
                return Err(Failure::engine(
                    "MOVENG_UNSUPPORTED",
                    format!("'{}' hops over the extract result ('{name}') is not supported by the movement engine yet", step_type(step)),
                ));
            };
            let mut next = Vec::new();
            for (aliases, emission) in &current {
                let children = emission.children_of(&step.edge_type_id).iter().map(|child| Binding::Extracted { emission: child.clone(), root: false, id: crate::bindings::Identity::new() }).collect();
                for kept in self.keep_in_memory_hop(children, step, &path_scope(scope, aliases), span).await? {
                    let mut aliases = aliases.clone();
                    if let Some(alias) = &step.alias {
                        aliases.push((alias.clone(), kept.clone()));
                    }
                    let Binding::Extracted { emission, .. } = kept else { unreachable!("an extraction's children are its entities") };
                    next.push((aliases, emission));
                }
            }
            current = next;
        }
        Ok(current.into_iter().map(|(_, emission)| emission).collect())
    }

    /// Where a head walks from and through which graph (`headIterationsFrom`
    /// for a root that is an instance, a handle, the event or a record a walk
    /// landed on).
    async fn head_start(&self, binding: &Binding, root: &str) -> Result<Rc<Landed>, Failure> {
        let (read, start) = match binding {
            Binding::Instance(instance) => (self.instance_read(instance).await?, meta_position(&instance.adapter_slug)),
            Binding::Handle(handle) => {
                // A handle that bound no record has no position to walk from.
                let external_id = handle.record().get("externalId");
                if matches!(external_id, Js::Undefined) {
                    return Err(Failure::engine(
                        "MOVENG_UNSUPPORTED",
                        format!("block heads rooted at '{root}' (a handle binding) is not supported by the movement engine yet"),
                    ));
                }
                return Ok(Rc::new(handle_start(handle, self.instance_read(&handle.graph).await?)?));
            }
            Binding::Event => {
                let source = self.source.borrow().clone().expect("the event is seeded before the body runs");
                (source.read.clone(), source.position.to_js())
            }
            // A nested block: the hop off an enclosing block's landing, from
            // that very record, read as it is (its type), through the graph
            // it was landed in.
            Binding::Landed(landed) => return Ok(landed.clone()),
            _ => unreachable!("an adapter head is rooted at an instance, a handle, the event or a landing"),
        };
        Ok(Rc::new(Landed::new(start, None, read)))
    }

    /// The records `FIRST`/`LAST`/`ONLY` of a bare walk picks from
    /// (`selectedPositionBinding`): the walk a block head takes.
    pub(crate) async fn selection_landings(&self, root: &str, steps: &[TraversalStep], scope: &Rc<Scope>, slot: &movement_parser::ast::ExprSlot, pages: &Cell<usize>) -> Result<Vec<Rc<Landed>>, Failure> {
        let span = self.prepared.slot(slot).span_in_order(&slot.span);
        let binding = scope.resolve(root).ok_or_else(|| Failure::engine("MOVENG_RUNTIME", format!("'{root}' is not in scope — the checker should have caught this")))?;
        let (start, _) = self.walk_start(root, &binding).await?;
        let paths = self.source_head_paths(start, steps, scope, &span, Walking { pages, reads: &FieldReads::default(), held: &Cell::new(0) }).await?;
        Ok(paths
            .into_iter()
            .map(|(_, landing)| match landing {
                Binding::Landed(landed) => landed,
                _ => unreachable!("a source walk lands on records"),
            })
            .collect())
    }

    /// `instanceSourceRead`: the instance resolved as a source, once per
    /// (adapter, credential, construction arguments).
    pub(crate) async fn instance_read(&self, instance: &Rc<InstanceBinding>) -> Result<Rc<Read>, Failure> {
        let adapter_type = instance.adapter_slug.clone();
        let credentials_id = instance.credential_name.as_deref().and_then(|name| self.credential_id(name));
        let construction_args: std::collections::BTreeMap<String, String> = instance
            .construction_config
            .iter()
            .filter(|(k, _)| k != "dry_run")
            .map(|(k, v)| (k.clone(), crate::write::unquote_construction_arg(v)))
            .collect();
        let key = format!("source::{}::{}::{:?}", instance.adapter_slug, credentials_id.as_deref().unwrap_or(""), construction_args);
        if let Some((_, cached)) = self.source_reads.borrow().iter().find(|(k, _)| *k == key) {
            return Ok(cached.clone());
        }
        let resolved = self
            .resolve_adapter(&ResolveAdapter {
                adapter_type,
                credentials_id,
                construction_args: (!construction_args.is_empty()).then_some(construction_args),
                role: Role::Source,
                dry_run: false,
            })
            .await?
            .unwrap_or(Json::Null);
        let handle = host::instance_of(&resolved).ok_or_else(|| Failure::engine("MOVENG_RUNTIME", format!("adapters.resolve answered {resolved}")))?;
        let read = Rc::new(Read::of_resolved(&resolved, handle, instance.clone(), None));
        self.source_reads.borrow_mut().push((key, read.clone()));
        Ok(read)
    }

    /// `walkSourceHeadPaths` for one hop from `start`.
    pub(crate) async fn walk(&self, start: &Landed, step: &EdgeStep, scope: &Rc<Scope>, span: &Js) -> Result<Vec<Rc<Landed>>, Failure> {
        self.walk_until(start, step, scope, span, None).await
    }

    /// `walk`, its fetch paging no further once it has kept what `stop_at`
    /// waits for (None: every page).
    pub(crate) async fn walk_until(&self, start: &Landed, step: &EdgeStep, scope: &Rc<Scope>, span: &Js, stop_at: Option<StopAt<'_>>) -> Result<Vec<Rc<Landed>>, Failure> {
        start.read_as()?;
        let read = start.read.clone();
        if step.direction == EdgeDirection::Incoming && !read.incoming {
            return Err(Failure::unsupported(
                &format!("incoming block-head hops ('{}')", step.edge_type_id),
                &format!("source adapter '{}' cannot traverse incoming edges", read.adapter_type),
            ));
        }
        let pushdown = self.pushdown_args(start, step, &read, scope, &FieldReads::default(), span).await?;
        let stop_at = match stop_at {
            Some(stop_at) => Some(stop_at),
            None => early_stop(start, step, read.streams)?.map(StopAt::records),
        };
        let (kept, _, cut) = self.fetch(start, step, &read, Fetch { pushdown: &pushdown, paged: read.streams, stop_at, held: &Cell::new(0) }, scope, span).await?;
        self.ordered(Kept { records: kept, cut }, step, scope, span).await
    }

    /// What one hop's fetch is asked beyond its edge (`hop_pushdown`):
    /// its WHERE closed over the scope, its ORDER BY and LIMIT where they go
    /// with it; then the fields `reads` and its own clauses read off its
    /// records (crate::carried), none for a hop whose records nothing reads.
    async fn pushdown_args(&self, from: &Landed, step: &EdgeStep, read: &Read, scope: &Rc<Scope>, reads: &FieldReads, span: &Js) -> Result<Vec<(String, Js)>, Failure> {
        let mut pushdown = order_limit::hop_pushdown(step);
        // A bare name the scope binds is a variable, not the record's field:
        // a list it holds is the engine's to test (`membership_on_fields`).
        let field = |list: &Expression| match list {
            Expression::Property { field_only: true, .. } | Expression::EdgeProperty { field_only: true, .. } => true,
            Expression::EdgeProperty { .. } if read.edge_properties => true,
            Expression::Property { property_type_id: name, .. } | Expression::EdgeProperty { property_type_id: name, .. } => scope.resolve(name).is_none(),
            _ => false,
        };
        if pushdown.where_.is_some_and(|w| !order_limit::membership_on_fields(w, &field)) {
            pushdown.withhold_where();
        }
        let substitutions = self.closed_over(&pushdown, step, read, scope, span).await?;
        let substitutions = substitutions.unwrap_or_else(|| {
            pushdown.withhold_where();
            Vec::new()
        });
        // Decided on what the module is sent: a value the engine could not
        // put in reaches it as an expression it may ignore.
        if let Some(w) = pushdown.where_
            && !source_applies_where(from, step, w, &substitutions)?
        {
            pushdown.withhold_limit();
        }
        let mut members = pushdown.members(&substitutions);
        let fields = reads.named(step, &|name| scope.resolve(name).is_none());
        if !fields.is_empty() {
            members.push(("fields".into(), Js::array(fields.into_iter().map(Js::str).collect())));
        }
        Ok(members)
    }

    /// One hop's fetch from `start`, through the read wrapper's `getRelated`
    /// or, `paged`, the instance's stream a page at a time; each record kept
    /// when it is a member the hop is about and its WHERE holds. With the
    /// records it kept, how many pages it asked the module for.
    async fn fetch(&self, from: &Landed, step: &EdgeStep, read: &Rc<Read>, how: Fetch<'_>, scope: &Rc<Scope>, span: &Js) -> Result<(Vec<Rc<Landed>>, usize, bool), Failure> {
        let Fetch { pushdown, paged, stop_at, held } = how;
        let start = &from.position();
        // What every record the hop reaches is read as: the type its edge
        // lands on off the type `from` is read as, whatever its module
        // stamps on it (`Landed::declare`), set before its WHERE reads it.
        let landing = crate::edge_count::landing_of(read.graph.schema.as_ref(), from.read_as()?.as_deref(), step);
        let landing = landing.as_deref();
        let gate = member_gate(step, from)?;
        let mut args = vec![("fieldId", Js::str(step.edge_type_id.clone())), ("direction", Js::str(direction_text(step.direction)))];
        args.extend(pushdown.iter().map(|(k, v)| (k.as_str(), v.clone())));
        let mut kept = Vec::new();
        let mut asked = 0;
        let mut cut = false;
        if paged {
            let mut pages = Pages::new(start, args);
            // What the module answered, before the hop's WHERE: what the
            // edge's declared count is held to.
            let mut answered = 0;
            while let Some(items) = self.next_page(read, &mut pages).await? {
                for item in items {
                    answered += 1;
                    let answered = Answered { position: get(&item, "position"), item: &item, landing };
                    if self.keep(&mut kept, answered, step, read, gate.as_ref(), scope, span).await? {
                        self.hold_one(held, step)?;
                    }
                }
                if let Some(stop_at) = stop_at
                    && stop_at.reached(&kept)?
                {
                    break;
                }
            }
            asked = pages.asked;
            cut = pages.cut;
            if pages.cut && !cut_answers(from, step, kept.len())? {
                return Err(walk_cut(from, step, read));
            }
            crate::edge_count::enforce(from, step, answered)?;
        } else {
            let related = self.related_items(start, step, read, args).await?;
            crate::edge_count::enforce(from, step, related.len())?;
            for (position, item) in related {
                if self.keep(&mut kept, Answered { position, item: &item, landing }, step, read, gate.as_ref(), scope, span).await? {
                    self.hold_one(held, step)?;
                }
            }
        }
        Ok((kept, asked, cut))
    }

    /// The next page of `pages`, None past the last. A module that answers
    /// the cursor it was sent, or pages on past `MAX_RELATED_PAGES`, fails.
    async fn next_page(&self, read: &Read, pages: &mut Pages<'_>) -> Result<Option<Vec<Js>>, Failure> {
        if pages.ended {
            return Ok(None);
        }
        if pages.asked >= MAX_RELATED_PAGES {
            return Err(Failure::Engine {
                class: ErrorClass::Error,
                message: format!("paged traversal: still not exhausted after {MAX_RELATED_PAGES} pages; refusing to walk further."),
            });
        }
        let mut page_args = pages.args.clone();
        if let Some(cursor) = &pages.cursor {
            page_args.push(("cursor", cursor.clone()));
        }
        let page = self.call_adapter_at(&read.instance, "iterateRelatedPage", pages.start, page_args).await?;
        pages.asked += 1;
        let next = get(&page, "nextCursor");
        if let Some(previous) = pages.cursor.as_ref().filter(|_| !next.is_nullish())
            && js::json_stringify(&next, 0) == js::json_stringify(previous, 0)
        {
            return Err(Failure::Engine {
                class: ErrorClass::Error,
                message: format!("paged traversal: the page for cursor {} answered the same cursor again, so it would never end.", js::json_stringify(previous, 0)),
            });
        }
        let items = list_items(&get(&page, "items"))?;
        if next.is_nullish() {
            pages.ended = true;
            pages.cut = matches!(get(&page, "more"), Js::Bool(true));
        } else {
            pages.cursor = Some(next);
        }
        Ok(Some(items))
    }

    /// The read wrapper's `getRelated`, each record answered restamped: a
    /// hop off the meta root is a collection scan, its records stamped with
    /// the collection's target; any other is stamped from its origin's
    /// natural type.
    async fn related_items(&self, start: &Js, step: &EdgeStep, read: &Rc<Read>, args: Vec<(&str, Js)>) -> Result<Vec<(Js, Js)>, Failure> {
        self.related_items_as(start, step, read, args, None).await
    }

    /// `related_items`, its answer the `envelope` the host makes files in.
    async fn related_items_as(&self, start: &Js, step: &EdgeStep, read: &Rc<Read>, mut args: Vec<(&str, Js)>, envelope: Option<&str>) -> Result<Vec<(Js, Js)>, Failure> {
        let schema = read.graph.schema.as_ref();
        let (from, landed_type) = if record_type(start).as_deref() == Some("meta") {
            (start.clone(), schema.and_then(|s| s.collections.get(&step.edge_type_id)).map(|c| c.target.clone()))
        } else {
            let surface = record_type(start).or_else(|| read.start_surface_type.clone());
            let from = restamp(start, surface.as_deref(), &read.adapter_type);
            let surface = surface.map(|surface| crate::stamp::stamp_key(schema, &surface)).transpose()?;
            // The one edge that crosses by its address rather than its name
            // (kg.ts `surfaceReadAdapter`): the system's resources edge (the
            // schema's `resources`, the knowledge graph's `Resources`) goes to
            // the adapter as the reserved field id, its display name free for
            // a system's own edge to share. Every language version.
            let reserved = step.direction == EdgeDirection::Outgoing
                && surface
                    .as_deref()
                    .and_then(|surface| schema?.positions.get(surface)?.edges.get(&step.edge_type_id))
                    .is_some_and(|edge| edge.resources == Some(true));
            if reserved {
                for (key, value) in args.iter_mut() {
                    if *key == "fieldId" {
                        *value = Js::str(RESOURCES_REFERENCE_FIELD_ID);
                    }
                }
            }
            (from, landed_surface_type(schema, surface.as_deref(), &step.edge_type_id, step.direction))
        };
        let related = self.call_adapter_enveloped(&read.instance, "getRelated", &from, args, envelope).await?;
        let mut items = Vec::new();
        for item in list_items(&related)? {
            let position = get(&item, "position");
            let natural = stamped_position_name(schema, &position)?.or_else(|| landed_type.clone());
            items.push((restamp(&position, natural.as_deref(), &read.adapter_type), item));
        }
        Ok(items)
    }

    /// `stepExistsCursor` from a record in a graph: the hop's `getRelated`
    /// with its pushdown, every record it answered (the gate and the WHERE
    /// are the caller's); or, `deciding`, each record tested as its page
    /// arrives, the first that settles the EXISTS ending the reading.
    pub(crate) async fn related(&self, from: &Landed, step: &EdgeStep, scope: &Rc<Scope>, reads: &FieldReads, span: &Js, deciding: Option<&Deciding<'_>>) -> Result<Stepped, Failure> {
        let (start, read) = (&from.position(), &from.read);
        let landing = crate::edge_count::landing_of(read.graph.schema.as_ref(), from.read_as()?.as_deref(), step);
        let pushdown = self.pushdown_args(from, step, read, scope, reads, span).await?;
        let mut args = vec![("fieldId", Js::str(step.edge_type_id.clone())), ("direction", Js::str(direction_text(step.direction)))];
        args.extend(pushdown.iter().map(|(k, v)| (k.as_str(), v.clone())));
        let landed_of = |position: Js, item: &Js| {
            let edge_properties = match get(item, "edgeProperties") {
                Js::Undefined => None,
                properties => Some(properties),
            };
            let landed = Landed::new(position, edge_properties, read.clone());
            landed.declare(landing.clone());
            landed.carry(Carried::of_item(item));
            Rc::new(landed)
        };
        if !read.streams {
            let related = self.related_items(start, step, read, args).await?;
            crate::edge_count::enforce(from, step, related.len())?;
            let reached = related.into_iter().map(|(position, item)| Binding::Landed(landed_of(position, &item))).collect();
            return Ok(Stepped { reached, found: false, cut: None });
        }
        // An edge that declares a count is held to it over every record it
        // answered, so its EXISTS reads them all (as `early_stop` does).
        let deciding = match deciding {
            Some(deciding) if crate::edge_count::declared(read.graph.schema.as_ref(), from.read_as()?.as_deref(), step).is_none() => Some(deciding),
            _ => None,
        };
        let mut pages = Pages::new(start, args);
        let (mut related, mut answered) = (Vec::new(), 0);
        while let Some(items) = self.next_page(read, &mut pages).await? {
            for item in items {
                answered += 1;
                let landed = landed_of(get(&item, "position"), &item);
                match deciding {
                    Some(deciding) if self.settles(deciding, step, &landed, span).await? => return Ok(Stepped { reached: Vec::new(), found: true, cut: None }),
                    Some(_) => {}
                    None => related.push(landed),
                }
            }
        }
        crate::edge_count::enforce(from, step, answered)?;
        let cut = match (pages.cut, step.cardinality.is_some()) {
            (false, _) => None,
            // An ORDER BY or a LIMIT keeps the first records of the whole
            // list, so the cut decides now, as a walk's does. The member
            // gate and the WHERE are the caller's, so how many of these the
            // hop keeps is not known here: the cut passes only where every
            // record answered is kept.
            (true, true) => {
                let all_kept = step.expression_filter.is_none() && member_gate(step, from)?.is_none();
                if !(all_kept && cut_answers(from, step, related.len())?) {
                    return Err(walk_cut(from, step, read));
                }
                None
            }
            // Any record of a cut list is a record of the whole list, so
            // the cut fails the EXISTS only if nothing settles it true.
            (true, false) => Some(walk_cut(from, step, read)),
        };
        Ok(Stepped { reached: related.into_iter().map(Binding::Landed).collect(), found: false, cut })
    }

    /// Whether one record of an EXISTS' last hop settles it true: its
    /// member gate admits it, the hop's WHERE keeps it, and the EXISTS'
    /// own WHERE holds of the path it ends.
    async fn settles(&self, deciding: &Deciding<'_>, step: &EdgeStep, landed: &Rc<Landed>, span: &Js) -> Result<bool, Failure> {
        let binding = Binding::Landed(landed.clone());
        if !self.gated_keeps_binding(step, deciding.gate, &binding, deciding.at, span).await? {
            return Ok(false);
        }
        let Some(where_) = deciding.where_ else { return Ok(true) };
        let mut aliases = deciding.aliases.to_vec();
        if let Some(alias) = &step.alias {
            aliases.push((alias.clone(), binding.clone()));
        }
        self.decides(where_, &path_scope(deciding.scope, &aliases), scoped_at(&binding), span).await
    }

    /// ORDER BY / LIMIT over what one fetch kept (`apply_hop_order_limit`),
    /// each key read off its record (all at once, as `sortByOrderKey`'s
    /// `Promise.all` reads them). A list the module cut is the exception:
    /// the engine does not hold the whole list, so its own sort would pick
    /// from the records before the cut only; the module's order stands and
    /// the first N are taken (`cut_answers` has already held that the walk
    /// states a LIMIT that is met and a module order that is the walk's).
    async fn ordered(&self, kept: Kept, step: &EdgeStep, scope: &Rc<Scope>, span: &Js) -> Result<Vec<Rc<Landed>>, Failure> {
        let cardinality = step.cardinality.as_ref();
        let Kept { records: kept, cut } = kept;
        if cut {
            let plan = order_limit::apply_hop_limit(kept.len(), cardinality);
            return Ok(plan.into_iter().map(|i| kept[i].clone()).collect());
        }
        let keys = match cardinality.and_then(|c| c.order_by.as_deref()) {
            Some(key) if crate::call::calls_a_function_in(key, scope) => {
                let mut keys = Vec::with_capacity(kept.len());
                for landed in &kept {
                    keys.push(self.order_key(key, step, landed.clone(), scope, span).await?);
                }
                Some(keys)
            }
            Some(key) => {
                let reads: Vec<_> = kept.iter().map(|landed| self.order_key(key, step, landed.clone(), scope, span)).collect();
                Some(join_all(reads).await.into_iter().collect::<Result<Vec<Js>, Failure>>()?)
            }
            None => None,
        };
        let plan = order_limit::apply_hop_order_limit(kept.len(), cardinality, keys.as_deref());
        Ok(plan.into_iter().map(|i| kept[i].clone()).collect())
    }

    /// One more record the walk holds (`Walking::held`), failing at the
    /// first past the limit on a list.
    pub(crate) fn hold_one(&self, held: &Cell<usize>, step: &EdgeStep) -> Result<(), Failure> {
        held.set(held.get() + 1);
        let limit = self.input.limits.max_collection_items;
        if held.get() > limit {
            return Err(Failure::Limit(crate::limits::LimitExceeded::kept_records(&step.edge_type_id, limit)));
        }
        Ok(())
    }

    /// One record the fetch answered: kept when it is a member the hop is
    /// about and its WHERE holds. Whether it was kept.
    #[allow(clippy::too_many_arguments)]
    async fn keep(
        &self,
        kept: &mut Vec<Rc<Landed>>,
        Answered { position, item, landing }: Answered<'_>,
        step: &EdgeStep,
        read: &Rc<Read>,
        gate: Option<&MemberGate>,
        scope: &Rc<Scope>,
        span: &Js,
    ) -> Result<bool, Failure> {
        let filter = match (gate, step.expression_filter.as_deref()) {
            (Some(gate), Some(written)) => match gate.where_for(read.graph.schema.as_ref(), &position, written)? {
                Some(filter) => Some(filter),
                None => return Ok(false),
            },
            (_, written) => written,
        };
        let edge_properties = match get(item, "edgeProperties") {
            Js::Undefined => None,
            properties => Some(properties),
        };
        let landed = Rc::new(Landed::new(position, edge_properties, read.clone()));
        landed.declare(landing.map(str::to_string));
        landed.carry(Carried::of_item(item));
        if let Some(filter) = filter
            && !self.hop_keeps(filter, step, landed.clone(), scope, span).await?
        {
            return Ok(false);
        }
        kept.push(landed);
        Ok(true)
    }

    /// `closed_over`: each leaf of the pushed WHERE that names a
    /// scalar, or a list of scalars, the hop's scope already holds, with
    /// that value. What reads the hop's own record stays a reference — its
    /// alias, a bare field, a bare name on an edge that can carry inline
    /// properties — as does an ambient. A name the scope binds to anything
    /// else (a record, a list holding an absent member or a record), or a
    /// read that fails here (the engine reads it again per record and
    /// reports it there), would reach the module as a name it reads as a
    /// field: `None`, the WHERE is the engine's — except a limit met, which
    /// ends the segment here.
    async fn closed_over<'s>(
        &self,
        pushdown: &order_limit::Pushdown<'s>,
        step: &EdgeStep,
        read: &Read,
        scope: &Rc<Scope>,
        span: &Js,
    ) -> Result<Option<Vec<Substitution<'s>>>, Failure> {
        let Some(where_) = pushdown.where_ else { return Ok(Some(Vec::new())) };
        // `Ok(None)`: the record's own read, left as it is; `Err(())`: a
        // name the scope holds that no module can be sent.
        let bound = |name: &str| -> Result<Option<Js>, ()> {
            if step.alias.as_deref() == Some(name) {
                return Ok(None);
            }
            match scope.resolve(name) {
                None => Ok(None),
                Some(Binding::Value(value)) => order_limit::pushable_value(&value.value).map(Some).ok_or(()),
                Some(_) => Err(()),
            }
        };
        let mut substitutions = Vec::new();
        for leaf in crate::filter::pure_leaf_reads(where_).expect("a pushed WHERE is pure") {
            let value = match leaf {
                Expression::Meta { .. } => Ok(None),
                // A hop's alias read is the field the source tests.
                Expression::Property { field_only: true, .. } | Expression::EdgeProperty { field_only: true, .. } => Ok(None),
                Expression::EdgeProperty { property_type_id, .. } => if read.edge_properties { Ok(None) } else { bound(property_type_id) },
                Expression::Property { property_type_id, .. } => bound(property_type_id),
                Expression::AliasRef { name } => bound(name),
                Expression::Traverse { alias_root, .. } => match alias_root {
                    Some(root) if step.alias.as_deref() != Some(root.as_str()) => {
                        match self.evaluate_in(leaf, scope, Some(span.clone()), None).await {
                            Ok(evaluated) => order_limit::pushable_value(&evaluated.value).map(Some).ok_or(()),
                            Err(Stop::Thrown(Failure::Limit(limit))) => return Err(Failure::Limit(limit)),
                            Err(_) => Err(()),
                        }
                    }
                    _ => Ok(None),
                },
                _ => Ok(None),
            };
            match value {
                Ok(Some(value)) => substitutions.push(Substitution { leaf, value }),
                Ok(None) => {}
                Err(()) => return Ok(None),
            }
        }
        Ok(Some(substitutions))
    }

    /// `hopFilterKeeps`: the WHERE over one landed record, the hop's alias
    /// naming it. A pure WHERE is decided a top-level conjunct at a time,
    /// each leaf read once when its conjunct is reached (`decidePurePredicate`:
    /// a false conjunct ends it, so no field it ruled out is read); any other
    /// is evaluated whole.
    pub(crate) async fn hop_keeps(&self, filter: &Expression, step: &EdgeStep, landed: Rc<Landed>, scope: &Rc<Scope>, span: &Js) -> Result<bool, Failure> {
        let at = self.landed_scope(step, &landed, scope);
        self.decides(filter, &at, Scoped::Landed(landed), span).await
    }

    /// `evalScopedFilter`, its answer's truthiness: a filter scoped at
    /// `subject`, a pure one decided a conjunct at a time.
    pub(crate) async fn decides(&self, filter: &Expression, at: &Rc<Scope>, subject: Scoped, span: &Js) -> Result<bool, Failure> {
        if crate::filter::pure_leaf_reads(filter).is_none() {
            return Ok(self.evaluate_scoped(filter, at, Some(span.clone()), Some(subject)).await.map_err(stopped)?.value.truthy());
        }
        // A hop's alias read (`m.email`) is kept apart from a bare name of the
        // same text, which may be a variable (`m.email == email`).
        let mut reads: HashMap<String, Js> = HashMap::new();
        let mut fields: HashMap<String, Js> = HashMap::new();
        let mut last = Js::Bool(true);
        for conjunct in crate::unique::and_conjuncts(filter) {
            for leaf in crate::filter::pure_leaf_reads(conjunct).expect("a conjunct of a pure predicate is pure") {
                let field_only = matches!(leaf, Expression::Property { field_only: true, .. } | Expression::EdgeProperty { field_only: true, .. });
                let into = if field_only { &mut fields } else { &mut reads };
                if let std::collections::hash_map::Entry::Vacant(read) = into.entry(crate::filter::leaf_read_key(leaf)) {
                    read.insert(self.evaluate_scoped(leaf, at, Some(span.clone()), Some(subject.clone())).await.map_err(stopped)?.value);
                }
            }
            let read = |name: &str| reads.get(name).cloned().unwrap_or(Js::Undefined);
            let read_field = |name: &str| fields.get(name).cloned().unwrap_or(Js::Undefined);
            // The host's clock is asked once per conjunct that reaches a
            // `WITHIN` (expression.ts `decideWithClock`), not per `WITHIN`.
            let now: RefCell<Option<f64>> = RefCell::new(None);
            let now = &now;
            let ask = |_: FilterOperator, l: Js, r: Js| -> crate::filter::Comparing<'_> { Box::pin(async move { self.within(l, r, now).await }) };
            last = crate::filter::evaluate_predicate_with(
                conjunct,
                &read,
                crate::filter::PredicateOptions { ask: Some(&ask), read_field: Some(&read_field), call: None },
            )
                .await
                .map_err(|e| Failure::of_eval(e, "the Rust engine does not reproduce it"))?;
            if !last.truthy() {
                return Ok(false);
            }
        }
        Ok(last.truthy())
    }

    /// Where a walk off `name` starts, the graph it reads through, and what
    /// `name` is, for a message (`traverseFrom`'s cases).
    pub(crate) async fn walk_start(&self, name: &str, binding: &Binding) -> Result<(Rc<Landed>, String), Failure> {
        match binding {
            Binding::Event => {
                let source = self.source.borrow().clone().expect("the event is seeded before the body runs");
                Ok((Rc::new(Landed::new(source.position.to_js(), None, source.read.clone())), "the event position".into()))
            }
            Binding::Landed(landed) => Ok((landed.clone(), "a traversed source record".into())),
            Binding::Instance(instance) => Ok((Rc::new(Landed::new(meta_position(&instance.adapter_slug), None, self.instance_read(instance).await?)), format!("the '{name}' graph"))),
            Binding::Handle(handle) => {
                // `handleRecord`: a handle that bound no record has none to walk from.
                let external_id = handle.record().get("externalId");
                if matches!(external_id, Js::Undefined) {
                    return Err(Failure::unsupported(&format!("traversing from a write handle ('{name}')"), "the handle bound no readable record to traverse from"));
                }
                Ok((Rc::new(handle_start(handle, self.instance_read(&handle.graph).await?)?), "a write handle".into()))
            }
            // A pick that found nothing (`top = FIRST(…)`, null).
            Binding::Value(_) => Err(Failure::unsupported(&format!("traversing from a value binding ('{name}')"), "source/handle traversal is E2 scope")),
            _ => Err(Failure::unreproduced(&format!("reading '{name}' in an expression"), "the Rust engine walks from the event, an instance, a handle or a landed record")),
        }
    }

    /// `walkAdapterPositions`: plain edge hops from `start`, each origin's
    /// fetch filtered, ordered and bounded on its own, in the scope of the
    /// hops its path crossed (`hop_paths`). No hops: the start itself.
    /// `held` is the walk statement's one count (`Walking::held`), shared
    /// by each start record it walks from.
    pub(crate) async fn walk_adapter(&self, start: &Rc<Landed>, steps: &[TraversalStep], name: &str, scope: &Rc<Scope>, span: &Js, held: &Cell<usize>) -> Result<Vec<Rc<Landed>>, Failure> {
        let read = &start.read;
        let reads = FieldReads::default().with_steps(steps);
        let mut paths: Vec<PathSoFar> = vec![(Vec::new(), start.clone())];
        for step in steps {
            let TraversalStep::Edge(step) = step else {
                return Err(Failure::engine(
                    "MOVENG_UNSUPPORTED",
                    format!("'{}' hops in a traversal from '{name}' is not supported by the movement engine yet", step_type(step)),
                ));
            };
            if step.direction == EdgeDirection::Incoming && !read.incoming {
                return Err(Failure::unsupported(
                    &format!("incoming hops ('{}')", step.edge_type_id),
                    &format!("source adapter '{}' cannot traverse incoming edges", read.adapter_type),
                ));
            }
            paths = self.hop_paths(&paths, step, read, read.streams, scope, span, Walking { pages: &Cell::new(0), reads: &reads, held }).await?;
            if paths.is_empty() {
                break;
            }
        }
        Ok(paths.into_iter().map(|(_, landed)| landed).collect())
    }

    /// The reads of a walk that holds many records: their list, in the
    /// walk's order (empty for none), their trails unioned.
    pub(crate) fn listed(&self, results: Vec<Evaluated>) -> Evaluated {
        let mut origins = OriginsOnce::default();
        for result in &results {
            let Prov::Built(trail) = &result.prov else { unreachable!("a walk's reads build their trails") };
            for &origin in &trail.origins {
                origins.add(origin);
            }
        }
        Evaluated { value: Js::array(results.into_iter().map(|r| r.value).collect()), prov: Prov::Built(Trail { origins: origins.into_list(), direct: None }) }
    }

    /// `hopOrderKeyReader`: the hop's ORDER BY key over one landed record.
    async fn order_key(&self, key: &Expression, step: &EdgeStep, landed: Rc<Landed>, scope: &Rc<Scope>, span: &Js) -> Result<Js, Failure> {
        let at = self.landed_scope(step, &landed, scope);
        Ok(self.evaluate_in(key, &at, Some(span.clone()), Some(landed)).await.map_err(stopped)?.value)
    }

    /// The hop's own scope over one landed record: its alias names it.
    fn landed_scope(&self, step: &EdgeStep, landed: &Rc<Landed>, scope: &Rc<Scope>) -> Rc<Scope> {
        match &step.alias {
            Some(alias) => {
                let child = scope.child();
                child.declare(alias.clone(), Binding::Landed(landed.clone()));
                child
            }
            None => scope.clone(),
        }
    }

    /// A `WITHIN` in a pure predicate's decision (the one comparison
    /// `compare_values` hands back), measured from `now`: the host's clock,
    /// asked the first time the decision reaches one.
    pub(crate) async fn within(&self, left: Js, right: Js, now: &RefCell<Option<f64>>) -> Result<bool, EvalError> {
        let cached = *now.borrow();
        let at = match cached {
            Some(at) => at,
            None => self.clock_now().await.map_err(Failure::into_eval)?,
        };
        *now.borrow_mut() = Some(at);
        Ok(crate::filter::within(&left, &right, at))
    }

    /// A name a position-scoped evaluation reads off its landed record
    /// (`case 'edge_property'` / `readScopedProperty`): for an edge
    /// property, the walked edge's inline property first, then a value
    /// binding of that name; then the record's field. A hop's alias read
    /// (`field_only`) skips the binding.
    pub(crate) async fn scoped_field(&self, landed: &Landed, field: &str, read: ScopedRead, scope: &Scope) -> Result<Evaluated, Failure> {
        if read.edge {
            let inline = landed.edge_properties.as_ref().map_or(Js::Undefined, |p| get(p, field));
            if !matches!(inline, Js::Undefined) {
                return Ok(Evaluated { value: inline, prov: Prov::Built(Trail::default()) });
            }
            if !read.field_only
                && let Some(Binding::Value(value)) = scope.resolve(field)
            {
                return Ok(Evaluated { value: value.value, prov: Prov::Built(value.trail.unwrap_or_default()) });
            }
        }
        self.landed_field(landed, field).await
    }

    /// `readSourcePositionField` for a landed record: the adapter's
    /// `getFieldValue` through the read wrapper, a `field_miss` traced for a
    /// field a raw-payload position does not carry, and the read's
    /// `source_field` origin.
    pub(crate) async fn landed_field(&self, landed: &Landed, field: &str) -> Result<Evaluated, Failure> {
        let read = &landed.read;
        let surface = read_surface(landed);
        let position = &surface;
        // Through the read wrapper, a file is what the catalog declares one
        // (the host makes it); the adapter itself, read raw, answers data.
        let typed = crate::file::declared_field_type(read.graph.schema.as_ref(), record_type(position).as_deref(), field)?;
        let declared = if read.raw { None } else { typed };
        // What the field's type promises is the type the program reads the
        // record as (a walk's landing, which its module may stamp otherwise).
        let promised = match landed.declared_record() {
            Some(read_as) => crate::file::declared_field_type(read.graph.schema.as_ref(), Some(&read_as), field)?,
            None => typed,
        };
        let value = match self.carried_value(landed, field, typed) {
            Some(value) => value,
            None => self.field_value_at(&read.instance, position, field, declared).await?,
        };
        let stable = is_stable(&landed.position());
        if value.is_nullish() && !stable {
            self.trace_miss_in(&read.graph.name, &position_data(&landed.position()), field);
        }
        let value = if landed.could_not_read(field) { value } else { as_declared(read.graph.schema.as_ref(), promised, value) };
        let mut entries = vec![
            ("kind", Js::str("source_field")),
            ("instance", Js::str(read.graph.name.clone())),
            ("adapterType", Js::str(read.adapter_type.clone())),
        ];
        if stable && let Some(record_type) = record_type(&landed.position()) {
            entries.push(("recordType", Js::str(record_type)));
        }
        let id = record_id(&landed.position());
        if !matches!(id, Js::Undefined) {
            entries.push(("externalId", id));
        }
        entries.push(("field", Js::str(field)));
        let origin = self.mint_origin(env::object_of(entries));
        Ok(Evaluated { value, prov: Prov::Built(Trail { origins: vec![origin], direct: Some(origin) }) })
    }

    /// The value `field` came with on `landed` (crate::carried), where it
    /// stands for the answer `getFieldValue` would give. Never a file's: the
    /// host makes a file of `getFieldValue`'s answer on its way back, by
    /// the type the catalog declares (`typed`) or, where this engine knows
    /// none, by the type its module describes, which may be a file wherever
    /// the value is not a scalar.
    fn carried_value(&self, landed: &Landed, field: &str, typed: Option<&FieldType>) -> Option<Js> {
        let value = landed.carried(field)?;
        let may_be_file = match typed {
            Some(typed) => crate::file::may_hold_file(typed),
            None => matches!(value, Js::Object(_) | Js::Array(_)),
        };
        (!may_be_file).then_some(value)
    }

    /// An adapter method whose argument object leads with `position`, the
    /// position sent by handle (crate::host `call_at`): registered with the
    /// host the first time it is named, by its number after.
    pub(crate) async fn call_adapter_at(&self, instance: &Instance, method: &str, position: &Js, rest: Vec<(&str, Js)>) -> Result<Js, Failure> {
        self.call_adapter_typed(instance, method, position, rest, None).await
    }

    /// `call_adapter_at`, its answer an envelope the host makes files in
    /// (`filesIn`, rust_host.ts).
    async fn call_adapter_enveloped(&self, instance: &Instance, method: &str, position: &Js, rest: Vec<(&str, Js)>, envelope: Option<&str>) -> Result<Js, Failure> {
        match envelope {
            None => self.call_adapter_at(instance, method, position, rest).await,
            Some(envelope) => self.call_adapter_with(instance, method, position, rest, None, Some(envelope)).await,
        }
    }

    /// `getFieldValue` of a field whose declared type is `files_at`: the host
    /// makes the files that type calls for (`filesAtType`, rust_host.ts) and
    /// hands them back as files; any other answer is data.
    pub(crate) async fn field_value_at(&self, instance: &Instance, position: &Js, field: &str, files_at: Option<&FieldType>) -> Result<Js, Failure> {
        let files_at = files_at.filter(|ty| crate::file::may_hold_file(ty));
        self.call_adapter_typed(instance, "getFieldValue", position, vec![("fieldId", Js::str(field))], files_at).await
    }

    async fn call_adapter_typed(&self, instance: &Instance, method: &str, position: &Js, rest: Vec<(&str, Js)>, files_at: Option<&FieldType>) -> Result<Js, Failure> {
        self.call_adapter_with(instance, method, position, rest, files_at, None).await
    }

    async fn call_adapter_with(&self, instance: &Instance, method: &str, position: &Js, rest: Vec<(&str, Js)>, files_at: Option<&FieldType>, files_in: Option<&str>) -> Result<Js, Failure> {
        let files_at = files_at.map(|ty| serde_json::to_value(ty).expect("a field type is JSON"));
        let mut request = match position {
            Js::Object(object) => {
                let (reference, first) = self.positions.borrow_mut().register(object);
                let value = if first { Some(self.encode(position)?) } else { None };
                let arg = host::adapters::PositionArg { reference, value };
                host::adapters::call_at(self.segment(), instance, method, arg, self.encode(&env::object_of(rest))?)
            }
            _ => {
                let mut args = vec![("position", position.clone())];
                args.extend(rest);
                host::adapters::call(self.segment(), instance, method, self.encode(&env::object_of(args))?)
            }
        };
        if let Some(files_at) = files_at {
            request.args["filesAt"] = files_at;
        }
        if let Some(files_in) = files_in {
            request.args["filesIn"] = Json::String(files_in.into());
        }
        self.adapter_answer(self.ask(self.budgeted(request)).await?)
    }
}

/// One record a fetch answered: its position as restamped, the item it
/// came in (with the values it carries, crate::carried), and the type the
/// hop lands on.
struct Answered<'i> {
    position: Js,
    item: &'i Js,
    landing: Option<&'i str>,
}

/// The positions a segment has named to its host, by handle number: empty
/// as a segment starts, never written into a park (a resumed run's segment
/// numbers its positions from 0 again). Each object is held, so its address
/// cannot be reused by another while the table looks it up by that address.
#[derive(Default)]
pub(crate) struct PositionTable {
    held: Vec<Rc<js::JsObject>>,
    by_address: HashMap<*const js::JsObject, u32>,
}

impl PositionTable {
    /// The object's handle, and whether this is the first time it is named.
    fn register(&mut self, object: &Rc<js::JsObject>) -> (u32, bool) {
        if let Some(&reference) = self.by_address.get(&Rc::as_ptr(object)) {
            return (reference, false);
        }
        let reference = self.held.len() as u32;
        self.held.push(object.clone());
        self.by_address.insert(Rc::as_ptr(object), reference);
        (reference, true)
    }
}

/// `describeHeadValue`.
fn describe_head_value(value: &Js) -> &'static str {
    match value {
        Js::Undefined | Js::Null => "nothing",
        Js::Array(_) => "a list",
        Js::String(_) => "text",
        Js::Number(_) => "a number",
        Js::Bool(_) => "true or false",
        _ => "a plain value",
    }
}

impl Run<'_> {
    /// What a bound block hands back, as `block_value` binds it. A landing
    /// that returned a list of records (an inner block's, a walk's, or none)
    /// returned one list, as the checker types it: it is a member of this
    /// block's list of lists, never a record of its list of records.
    pub(crate) fn block_value(&self, returned: Vec<Binding>) -> Result<Binding, Failure> {
        let returned = returned.into_iter().map(|landing| self.as_list_value(landing)).collect::<Result<Vec<_>, _>>()?;
        Ok(block_value(returned))
    }

    fn as_list_value(&self, landing: Binding) -> Result<Binding, Failure> {
        let Binding::Positions(records) = landing else { return Ok(landing) };
        let mut origins = OriginsOnce::default();
        let mut members = Vec::with_capacity(records.len());
        for record in records {
            self.entity_origins(&record)?.into_iter().for_each(|origin| origins.add(origin));
            members.push(match self.as_list_value(record)? {
                Binding::Value(value) => value.value,
                record => crate::record::held(record),
            });
        }
        Ok(Binding::Value(crate::env::ValueBinding { value: Js::array(members), trail: Some(crate::env::Trail { origins: origins.into_list(), direct: None }), many: false }))
    }
}

/// run.ts `blockValue`: values returned bind as the list of them, their
/// trails unioned; anything else (here: nothing returned) as the returned
/// records.
fn block_value(returned: Vec<Binding>) -> Binding {
    let values: Option<Vec<crate::env::ValueBinding>> =
        returned.iter().map(|b| if let Binding::Value(v) = b { Some(v.clone()) } else { None }).collect();
    match values {
        Some(values) if !values.is_empty() => {
            let mut origins = OriginsOnce::default();
            for value in &values {
                for &origin in value.trail.as_ref().map_or(&[][..], |t| &t.origins[..]) {
                    origins.add(origin);
                }
            }
            Binding::Value(crate::env::ValueBinding {
                value: Js::array(values.into_iter().map(|v| v.value).collect()),
                trail: Some(crate::env::Trail { origins: origins.into_list(), direct: None }),
                many: false,
            })
        }
        _ => Binding::Positions(returned),
    }
}

/// How one hop's fetch asks: what it pushes beyond its edge, and whether it
/// walks the instance's stream a page at a time (any walk over an instance
/// that streams) or asks `getRelated` once.
#[derive(Clone, Copy)]
struct Fetch<'a> {
    pushdown: &'a [(String, Js)],
    paged: bool,
    /// Page no further once it has kept what this waits for; None: every
    /// page.
    stop_at: Option<StopAt<'a>>,
    /// The walk's one count of the records it holds (`Walking::held`).
    held: &'a Cell<usize>,
}

/// A step's own `type`.
pub(crate) fn step_type(step: &TraversalStep) -> &'static str {
    match step {
        TraversalStep::Edge(_) => "edge",
        TraversalStep::LinkBack {} => "linkBack",
        TraversalStep::Resource(_) => "resource",
        TraversalStep::MetaEdge(_) => "meta_edge",
    }
}

/// A reading this engine hands back fails the run (a hop's WHERE or ORDER
/// BY never falls back: the run is this engine's).
fn stopped(stop: Stop) -> Failure {
    match stop {
        Stop::Thrown(failure) | Stop::Failed(failure, _) => failure,
        // A function a hop's WHERE or ORDER BY calls hands each of these
        // back as a failure (crate::call): one here is the engine's fault.
        Stop::Cancelled | Stop::Parked(_) | Stop::EndedQuietly | Stop::Declined(_) => {
            Failure::engine("MOVENG_RUNTIME", "a walk's WHERE or ORDER BY stopped other than by failing".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::{Probe, head_probe, resources_alias};
    use crate::bindings::{Binding, Identity, Scope};
    use crate::extract::emission::Emission;
    use crate::js::{Js, JsObject};

    /// A future that needs no host, run to its end.
    fn settled<F: std::future::Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        match future.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
            std::task::Poll::Ready(output) => output,
            std::task::Poll::Pending => panic!("an in-memory walk asked the host"),
        }
    }

    fn entity(fields: &[(&str, &str)], children: Vec<(String, Vec<Rc<Emission>>)>) -> Rc<Emission> {
        let mut object = JsObject::new();
        for (name, value) in fields {
            object.set((*name).to_string(), Js::str(*value));
        }
        Rc::new(Emission { node_name: "Entity".into(), fields: object, provenance: Vec::new(), origin: None, resources: Vec::new(), children })
    }

    /// An extraction's result walked two levels down, the second hop's WHERE
    /// reading the first hop's entity: groups `B` and `A`, each holding items
    /// `A` and `B`, so each group keeps only the item its own label names.
    #[test]
    fn a_walk_down_an_extraction_reads_each_path_s_own_entity() {
        let items = || vec![("items".to_string(), vec![entity(&[("v", "A")], Vec::new()), entity(&[("v", "B")], Vec::new())])];
        let groups = vec![("groups".to_string(), vec![entity(&[("label", "B")], items()), entity(&[("label", "A")], items())])];
        let root = entity(&[], groups);
        let Probe::Walk(steps) = head_probe("x", "-[g:groups]->-[i:items WHERE i.v == g.label]->", &[]).unwrap() else { panic!("a walk") };
        let value = |binding: &Binding| match binding {
            Binding::Extracted { emission, .. } => emission.fields.get("v").map(|v| v.to_js_string()),
            _ => None,
        };
        crate::run::with_bare_run("function m() {\n  x = 1\n}", |run| {
            let scope = Scope::root();
            let span = Js::Undefined;
            let probe = Probe::Walk(steps.clone());
            let head = Binding::Extracted { emission: root.clone(), root: true, id: Identity::new() };
            let paths = settled(run.head_iterations_from(head, "x", &probe, &scope, &span, super::Walking { pages: &std::cell::Cell::new(0), reads: &crate::carried::FieldReads::default(), held: &std::cell::Cell::new(0) })).unwrap_or_else(|_| panic!("the block head's walk failed"));
            let landed: Vec<Option<String>> = paths.iter().map(|(_, landing)| value(landing)).collect();
            assert_eq!(landed, vec![Some("B".to_string()), Some("A".to_string())]);
            let walked = settled(run.walk_extract(&root, &steps, "x", &scope, &span)).unwrap_or_else(|_| panic!("the expression's walk failed"));
            let read: Vec<Option<String>> =
                walked.into_iter().map(|emission| value(&Binding::Extracted { emission, root: false, id: Identity::new() })).collect();
            assert_eq!(read, vec![Some("B".to_string()), Some("A".to_string())]);
        });
    }

    /// `RESOURCES_HEAD_ALIAS`: `^\s*-\[\s*(ident)\s*:\s*(?:_resources|#resources)\b`.
    #[test]
    fn reads_a_resources_hops_alias_as_the_typescripts_pattern_does() {
        for (hops, alias) in [
            ("-[f:_resources]->", Some("f")),
            ("  -[ file : _resources WHERE type == \"FILE\"]->", Some("file")),
            ("-[r:#resources]->", Some("r")),
            ("-[r:_resources:TEXT]->", Some("r")),
            ("-[r:_resourcesx]->", None),
            ("-[:_resources]->", None),
            ("-[1f:_resources]->", None),
            ("-[c:companies]->-[f:_resources]->", None),
        ] {
            assert_eq!(resources_alias(hops).as_deref(), alias, "{hops}");
        }
    }
}

/// How `scoped_field` reads a name: as the bracket grammar's edge property
/// (the walked edge's inline property first), and whether it is a hop's
/// alias read, which no value binding answers.
#[derive(Clone, Copy)]
pub(crate) struct ScopedRead {
    pub edge: bool,
    pub field_only: bool,
}

/// A walk the engine limits over a module that pages stops early only where
/// its answer is the one reading everything gives (`early_stop`): each row
/// is run against a module that pages and against the same records answered
/// in one call, and the pages it asked are counted.
#[cfg(test)]
mod paging_parity {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use serde_json::{Value as Json, json};

    use crate::env;
    use crate::executor::{PendingRequest, Step};
    use crate::js::Js;
    use crate::unique::get;

    /// Every collection lands on 1,000 items paged 100 at a time in the
    /// order of `N` (ascending, as each declares), every tenth one kept by
    /// `Keep`. `Named` declares its order on the text `Name`, which the
    /// module pages in with case ignored; `Exact`'s
    /// landing declares `Keep ==`, so a LIMIT with that WHERE is sent
    /// (to a module that ignores it, or that cuts each page to it);
    /// `Tied` holds 200 items to each `N`.
    const CATALOG: &str = r#"{"adapters":{"crm":{"constructionArgs":[],"schemas":{"":{
        "positions":{
            "Item":{"properties":{"Id":"text","N":"number","Name":"text","Other":"number","Keep":"boolean"},"edges":{}},
            "DatedItem":{"properties":{"Id":"text","At":"date"},"edges":{}},
            "GappyItem":{"properties":{"Id":"text","N":{"kind":"maybeAbsent","of":"number"}},"edges":{}},
            "ExactItem":{"properties":{"Id":"text","N":"number","Name":"text","Other":"number","Keep":"boolean"},"edges":{},"propertyCapabilities":{"Keep":{"filterOperators":["eq"]}}},
            "Group":{"properties":{"Id":"text"},"edges":{
                "Members":{"target":"Item","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"N","direction":"asc"}}},
                "Latest":{"target":"Item","holds":"one","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"N","direction":"asc"}}}
            }}
        },
        "collections":{
            "Items":{"target":"Item","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"N","direction":"asc"}}},
            "Named":{"target":"Item","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"Name","direction":"asc"}}},
            "Tied":{"target":"Item","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"N","direction":"asc"}}},
            "Exact":{"target":"ExactItem","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"N","direction":"asc"}}},
            "Dated":{"target":"DatedItem","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"At","direction":"asc"}}},
            "Backwards":{"target":"Item","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"N","direction":"desc"}}},
            "Gappy":{"target":"GappyItem","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"N","direction":"asc"}}},
            "Refused":{"target":"Item","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"N","direction":"asc"}}},
            "Ceiling":{"target":"Item","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"N","direction":"asc"}}},
            "DatedCeiling":{"target":"DatedItem","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"At","direction":"asc"}}},
            "NewestCeiling":{"target":"DatedItem","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"At","direction":"desc"}}},
            "HalvesCeiling":{"target":"DatedItem","capability":{"filter":"native","order":"native","supportsLimit":true,"naturalOrder":{"field":"At","direction":"asc"}}},
            "Groups":{"target":"Group"},
            "Trio":{"target":"Group"}
        },
        "writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

    const PAGE: usize = 100;

    /// `Latest` holds two records a page apart, so that a walk which stops
    /// after the first page never sees the second.
    fn page_of(field: &str) -> usize {
        if field == "Latest" { 1 } else { PAGE }
    }

    fn record(record_type: &str, id: &str, fields: Vec<(&str, Js)>) -> Js {
        let identity = env::object_of(vec![("kind", Js::str("stable")), ("recordId", Js::str(id)), ("data", env::object_of(fields))]);
        env::object_of(vec![("adapterType", Js::str("crm")), ("recordType", Js::str(record_type)), ("identity", identity)])
    }

    /// What `field` holds off the record `from` (its id; none at the root).
    fn edge(field: &str, from: &str) -> Vec<Js> {
        if matches!(field, "Groups" | "Trio") {
            let groups: &[&str] = if field == "Trio" { &["g1", "g2", "g3"] } else { &["g1", "g2"] };
            return groups.iter().map(|id| record("Group", id, vec![("Id", Js::str(*id))])).collect();
        }
        let held = if field == "Latest" { 2 } else { 1000 };
        let prefix = if matches!(field, "Members" | "Latest") { format!("{from}-") } else { String::new() };
        let target = match field {
            "Exact" => "ExactItem",
            "Dated" | "DatedCeiling" | "NewestCeiling" | "HalvesCeiling" => "DatedItem",
            "Gappy" => "GappyItem",
            _ => "Item",
        };
        (0..held)
            .map(|i| {
                let n = match field {
                    "Tied" => (i / 200) as f64,
                    "Backwards" => (999 - i) as f64,
                    _ => i as f64,
                };
                let id = format!("{prefix}i{i}");
                if matches!(field, "DatedCeiling" | "NewestCeiling") {
                    // Whole seconds, in the edge's declared order: oldest first, or newest first.
                    let second = if field == "NewestCeiling" { 999 - i } else { i };
                    let at = format!("2024-01-05T10:{:02}:{:02}Z", second / 60, second % 60);
                    return record(target, &id, vec![("Id", Js::str(id.clone())), ("At", Js::str(at))]);
                }
                if matches!(field, "Dated" | "HalvesCeiling") {
                    // True order of instants, half a second apart; as text
                    // the half seconds (`:05.5Z`) sort before the whole ones
                    // (`:05Z`), as a `.` sorts before a `Z`.
                    let at = format!("2024-01-05T10:{:02}:{:02}{}Z", i / 2 / 60, i / 2 % 60, if i % 2 == 1 { ".5" } else { "" });
                    return record(target, &id, vec![("Id", Js::str(id.clone())), ("At", Js::str(at))]);
                }
                let mut fields = vec![
                    ("Id", Js::str(id.clone())),
                    ("N", Js::Number(n)),
                    // A vendor's text order (case ignored) that is not the
                    // engine's: past 500 the name is capitalised.
                    ("Name", Js::str(format!("{} {i:04}", if i < 500 { "item" } else { "Item" }))),
                    ("Other", Js::Number((999 - i) as f64)),
                    ("Keep", Js::Bool(i % 10 == 0)),
                ];
                if field == "Gappy" && i % 7 == 3 {
                    fields.retain(|(name, _)| *name != "N");
                }
                record(target, &id, fields)
            })
            .collect()
    }

    /// `walk` as a block's head, run, against a module that pages or one
    /// that answers in one call: the ids it returned, the pages asked of
    /// each edge, and the trace's `block` entries.
    fn run(walk: &str, paged: bool) -> (Vec<String>, BTreeMap<String, usize>, Vec<Json>) {
        run_as(walk, paged, false)
    }

    /// `honours`: a module sent a `limit` keeps only the kept records of
    /// each page, at most that many, and still offers the next page.
    fn run_as(walk: &str, paged: bool, honours: bool) -> (Vec<String>, BTreeMap<String, usize>, Vec<Json>) {
        let (done, pages, blocks) = drive(&go(walk), paged, honours);
        let Ok(Js::Array(returned)) = env::decode(&done["result"]["returned"]) else { panic!("a list returned: {done}") };
        (returned.items().iter().map(Js::to_js_string).collect(), pages, blocks)
    }

    /// A program whose one function returns the ids `walk` lands on.
    fn go(walk: &str) -> String {
        format!("import {{ crm }} from adapters\nsrc = crm()\nfunction Go() {{\n  ids = {walk} {{\n    return c.Id\n  }}\n  return ids\n}}")
    }

    /// `source` run to its end: what the segment finished with, the pages
    /// asked of each edge, and the trace's `block` entries.
    fn drive(source: &str, paged: bool, honours: bool) -> (Json, BTreeMap<String, usize>, Vec<Json>) {
        let driven = drive_module(source, Module { paged, honours, carries: Carries::Nothing });
        (driven.done, driven.pages, driven.blocks)
    }

    /// Which of the fields a fetch names the fake module answers with each
    /// record.
    #[derive(Clone, Copy, PartialEq)]
    enum Carries {
        Nothing,
        Named,
        /// The first name only.
        FirstNamed,
    }

    /// The fake module: whether it pages, whether it honours a LIMIT sent
    /// it (`run_as`), and which named fields it sends with each record.
    #[derive(Clone, Copy)]
    struct Module {
        paged: bool,
        honours: bool,
        carries: Carries,
    }

    /// A run driven to its end: what the segment finished with, the pages
    /// asked of each edge, the trace's `block` entries, the arguments of
    /// each fetch, and the field of each `getFieldValue`, in order.
    struct Driven {
        done: Json,
        pages: BTreeMap<String, usize>,
        blocks: Vec<Json>,
        fetches: Vec<Js>,
        field_reads: Vec<String>,
    }

    /// The item the module answers for `position`, with the named fields
    /// it `carries`.
    fn item(position: Js, args: &Js, carries: Carries) -> Js {
        let Js::Array(named) = get(args, "fields") else { return env::object_of(vec![("position", position)]) };
        let take = match carries {
            Carries::Nothing => return env::object_of(vec![("position", position)]),
            Carries::Named => named.items().len(),
            Carries::FirstNamed => 1,
        };
        let data = crate::traverse::position_data(&position);
        let mut fields = crate::js::JsObject::new();
        for name in named.items().iter().take(take) {
            let name = name.to_js_string();
            let value = match get(&data, &name) {
                Js::Undefined => Js::Null,
                value => value,
            };
            fields.set(name, value);
        }
        env::object_of(vec![("position", position), ("fields", Js::object(fields))])
    }

    fn drive_module(source: &str, module: Module) -> Driven {
        drive_limited(source, module, json!({}))
    }

    fn drive_with_limits(walk: &str, paged: bool, limits: Json) -> Driven {
        drive_limited(&go(walk), Module { paged, honours: false, carries: Carries::Nothing }, limits)
    }

    fn drive_limited(source: &str, Module { paged, honours, carries }: Module, limits: Json) -> Driven {
        let fetches: RefCell<Vec<Js>> = RefCell::default();
        let field_reads: RefCell<Vec<String>> = RefCell::default();
        let input = json!({
            "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
            "now": "2026-12-11T12:00:00.000Z", "event": null, "movementName": "Go", "recordsReturned": true, "args": [],
            "recording": { "level": "none" }, "limits": limits,
            "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
        });
        let methods = if paged { json!(["getRelated", "getFieldValue", "iterateRelated", "iterateRelatedPage"]) } else { json!(["getRelated", "getFieldValue"]) };
        let positions: RefCell<BTreeMap<u64, Js>> = RefCell::default();
        let pages: RefCell<BTreeMap<String, usize>> = RefCell::default();
        let blocks = RefCell::new(Vec::new());
        let serve = |request: &PendingRequest| match (request.family, request.method.as_str()) {
            ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
            ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "crm", "methods": methods } }),
            ("control.cancel", _) => json!({ "value": false }),
            ("trace", "append") => {
                let Ok(Js::Array(entries)) = env::decode(&request.args["entries"]) else { panic!("a list of entries") };
                blocks.borrow_mut().extend(entries.items().iter().map(env::json_of_js).filter(|e| e["kind"] == json!("block")));
                json!({})
            }
            ("adapters", "call") => {
                let handle = request.args["positionRef"].as_u64().unwrap();
                if let Some(position) = request.args.get("position") {
                    positions.borrow_mut().insert(handle, env::decode(position).unwrap());
                }
                let position = positions.borrow()[&handle].clone();
                let args = env::decode(&request.args["args"]).unwrap();
                let field = get(&args, "fieldId").to_js_string();
                let from = crate::traverse::record_id(&position).to_js_string();
                let method = request.args["method"].as_str().unwrap();
                match method {
                    "getFieldValue" => field_reads.borrow_mut().push(field.clone()),
                    _ => fetches.borrow_mut().push(args.clone()),
                }
                let result = match method {
                    "getRelated" => Js::array(edge(&field, &from).into_iter().map(|p| item(p, &args, carries)).collect()),
                    "iterateRelatedPage" if field == "Refused" => return json!({ "error": { "kind": "adapter_error", "message": "credential refused" } }),
                    "iterateRelatedPage" => {
                        let related = edge(&field, &from);
                        let at = match get(&args, "cursor") {
                            Js::Undefined => 0,
                            cursor => cursor.to_js_string().parse::<usize>().unwrap(),
                        };
                        *pages.borrow_mut().entry(field.clone()).or_default() += 1;
                        let size = page_of(&field);
                        if matches!(field.as_str(), "Ceiling" | "DatedCeiling" | "NewestCeiling" | "HalvesCeiling") {
                            // The module's own ceiling: three records, no next page, and its word that there were more.
                            let items = related.into_iter().take(3).map(|p| item(p, &args, carries)).collect();
                            return json!({ "value": { "result": env::encode_plain(&env::object_of(vec![("items", Js::array(items)), ("more", Js::Bool(true))])) } });
                        }
                        let next = if at + size < related.len() { Js::str((at + size).to_string()) } else { Js::Null };
                        let mut items: Vec<Js> = related.into_iter().skip(at).take(size).collect();
                        if let (true, Js::Number(limit)) = (honours, get(&args, "limit")) {
                            items.retain(|p| matches!(get(&crate::traverse::position_data(p), "Keep"), Js::Bool(true)));
                            items.truncate(limit as usize);
                        }
                        let items = items.into_iter().map(|p| item(p, &args, carries)).collect();
                        env::object_of(vec![("items", Js::array(items)), ("nextCursor", next)])
                    }
                    "getFieldValue" => get(&crate::traverse::position_data(&position), &field),
                    other => panic!("unexpected {other}"),
                };
                json!({ "value": { "result": env::encode_plain(&result) } })
            }
            other => panic!("unexpected {other:?}"),
        };
        let mut segment = crate::begin(&input.to_string()).unwrap();
        let mut step = segment.start().unwrap();
        let mut outstanding = std::collections::VecDeque::new();
        let done = loop {
            match step {
                Step::Done(done) => break done,
                Step::Pending(pending) => {
                    outstanding.extend(pending);
                    let request = outstanding.pop_front().expect("a request to answer");
                    let answer = crate::read_answer(&serve(&request).to_string()).unwrap();
                    step = segment.answer(request.id, answer).unwrap();
                }
            }
        };
        Driven { done, pages: pages.into_inner(), blocks: blocks.into_inner(), fetches: fetches.into_inner(), field_reads: field_reads.into_inner() }
    }

    /// What a fetch named, in order; None where it named nothing.
    fn named_in(fetch: &Js) -> Option<Vec<String>> {
        match get(fetch, "fields") {
            Js::Array(named) => Some(named.items().iter().map(Js::to_js_string).collect()),
            _ => None,
        }
    }

    /// A walk whose module sends the fields it filters, orders and reads on
    /// asks for none of them, and answers what asking for each answers.
    #[test]
    fn a_walk_whose_module_sends_the_fields_it_reads_asks_for_none() {
        let walk = "src-[c:Items WHERE c.Keep == true ORDER BY c.N DESC LIMIT 5]->";
        for paged in [true, false] {
            let asked = drive_module(&go(walk), Module { paged, honours: false, carries: Carries::Nothing });
            let sent = drive_module(&go(walk), Module { paged, honours: false, carries: Carries::Named });
            assert_eq!(sent.done, asked.done, "paged {paged}");
            assert_eq!(asked.done["result"]["returned"], json!(["l", ["i990", "i980", "i970", "i960", "i950"]]), "paged {paged}: {}", asked.done);
            assert!(asked.field_reads.len() > 1000, "paged {paged}: a module that ignores the list is asked per record");
            assert!(sent.field_reads.is_empty(), "paged {paged}: {:?}", sent.field_reads);
            assert!(sent.fetches.iter().all(|fetch| named_in(fetch) == Some(vec!["Keep".into(), "N".into(), "Id".into()])), "paged {paged}: {:?}", sent.fetches);
        }
    }

    /// Only the fields that came are taken; the rest are asked, as before.
    #[test]
    fn a_module_that_sends_some_of_the_named_fields_is_asked_for_the_rest() {
        let walk = "src-[c:Items WHERE c.Keep == true ORDER BY c.N LIMIT 5]->";
        let asked = drive_module(&go(walk), Module { paged: false, honours: false, carries: Carries::Nothing });
        let some = drive_module(&go(walk), Module { paged: false, honours: false, carries: Carries::FirstNamed });
        assert_eq!(some.done, asked.done);
        assert!(!some.field_reads.is_empty() && some.field_reads.iter().all(|field| field != "Keep"), "{:?}", some.field_reads);
        assert_eq!(some.field_reads.len(), asked.field_reads.len() - 1000, "one read of Keep per record saved");
    }

    /// A hop whose records nothing reads names no fields: its request is
    /// what it was before records came with them.
    #[test]
    fn a_hop_whose_records_nothing_reads_names_no_fields() {
        let walk = "src-[g:Groups]->-[c:Members WHERE c.Keep == true]->";
        let driven = drive_module(&go(walk), Module { paged: false, honours: false, carries: Carries::Named });
        let named: Vec<(String, Option<Vec<String>>)> = driven.fetches.iter().map(|fetch| (get(fetch, "fieldId").to_js_string(), named_in(fetch))).collect();
        assert_eq!(
            named,
            [("Groups".into(), None), ("Members".into(), Some(vec!["Keep".into(), "Id".into()])), ("Members".into(), Some(vec!["Keep".into(), "Id".into()]))],
            "{}",
            driven.done
        );
        assert!(driven.field_reads.is_empty());
    }

    fn ids(of: &[usize]) -> Vec<String> {
        of.iter().map(|i| format!("i{i}")).collect()
    }

    /// The walk fails at the first record kept past the list limit, while it
    /// fetches: no later page is asked for.
    #[test]
    fn a_walk_fails_at_the_first_record_past_the_list_limit() {
        for paged in [true, false] {
            let mut input = json!({});
            input["maxCollectionItems"] = json!(3);
            let driven = drive_with_limits("src-[c:Items]->", paged, input);
            let error = &driven.done["failed"]["error"];
            assert_eq!(error["code"], json!("MOVENG_LIMIT_COLLECTION_SIZE"), "paged {paged}: {}", driven.done);
            let message = error["message"].as_str().unwrap();
            assert!(message.starts_with("the walk over 'Items' kept more than 3 records, the most one list may hold (MOVEMENT_MAX_COLLECTION_ITEMS). Add a LIMIT or a narrower WHERE."), "{message}");
            if paged {
                assert_eq!(driven.pages.get("Items"), Some(&1), "the first page held the fourth record");
            }
        }
    }

    /// A call in a walk's WHERE builds its answer under the host's collection
    /// limit, not the default: 24 orders of four members pass a limit of 30
    /// and fail one of 10, which the default would never reach.
    #[test]
    fn a_call_in_a_walks_where_is_held_to_the_hosts_collection_limit() {
        let walk = "src-[c:Items WHERE c.N >= count(List.permutations([1, 2, 3, 4])) && c.N < 26]->";
        for (limit, fails) in [(30, false), (10, true)] {
            let mut input = json!({});
            input["maxCollectionItems"] = json!(limit);
            let driven = drive_with_limits(walk, false, input);
            if fails {
                let error = &driven.done["failed"]["error"];
                assert_eq!(error["code"], json!("MOVENG_LIMIT_COLLECTION_SIZE"), "limit {limit}: {}", driven.done);
                assert!(error["message"].as_str().unwrap().contains("List.permutations"), "limit {limit}: {}", driven.done);
            } else {
                assert_eq!(driven.done["result"]["returned"], json!(["l", ["i24", "i25"]]), "limit {limit}: {}", driven.done);
            }
        }
    }

    /// One count for the walk: the three groups it holds for its next hop
    /// and the members it keeps off each, across the groups. The sixth
    /// record held is the second member of the second group.
    #[test]
    fn a_walk_counts_its_kept_records_across_its_start_records_and_hops() {
        for paged in [true, false] {
            let mut input = json!({});
            input["maxCollectionItems"] = json!(5);
            let driven = drive_with_limits("src-[g:Trio]->-[c:Members WHERE c.N < 2]->", paged, input);
            let error = &driven.done["failed"]["error"];
            assert_eq!(error["code"], json!("MOVENG_LIMIT_COLLECTION_SIZE"), "paged {paged}: {}", driven.done);
            assert!(error["message"].as_str().unwrap().starts_with("the walk over 'Members' kept more than 5 records"), "{}", driven.done);
            let members: Vec<String> = driven.fetches.iter().filter(|f| get(f, "fieldId").to_js_string() == "Members").map(|f| get(f, "cursor").to_js_string()).collect();
            if paged {
                assert_eq!(driven.pages.get("Members"), Some(&11), "every page of the first group's members, the first of the second's: {members:?}");
            } else {
                assert_eq!(members.len(), 2, "the third group's members are never asked for");
            }
        }
    }

    /// Exactly the limit held passes: two groups and two members off each.
    #[test]
    fn a_walk_holding_exactly_the_limit_passes() {
        let mut input = json!({});
        input["maxCollectionItems"] = json!(6);
        let driven = drive_with_limits("src-[g:Groups]->-[c:Members WHERE c.N < 2]->", true, input);
        assert_eq!(driven.done["result"]["returned"], json!(["l", ["g1-i0", "g1-i1", "g2-i0", "g2-i1"]]), "{}", driven.done);
    }

    fn walk_cut(walk: &str) -> Json {
        drive_with_limits(walk, true, json!({})).done
    }

    #[test]
    fn a_page_saying_more_fails_a_walk_with_no_limit() {
        let done = walk_cut("src-[c:Ceiling]->");
        let error = &done["failed"]["error"];
        assert_eq!(error["code"], json!("MOVENG_WALK_CUT"), "{done}");
        let message = error["message"].as_str().unwrap();
        assert!(message.starts_with("The walk over 'Ceiling' stopped at \"crm\"'s own ceiling, and there were more records than it answered. Add a LIMIT to take only the first records, narrow the WHERE, or raise the module's ceiling setting (its README names it)."), "{message}");
    }

    #[test]
    fn a_limit_met_before_the_cut_passes() {
        let done = walk_cut("src-[c:Ceiling LIMIT 2]->");
        assert_eq!(done["result"]["returned"], json!(["l", ["i0", "i1"]]), "{done}");
        let done = walk_cut("src-[c:Ceiling LIMIT 3]->");
        assert_eq!(done["result"]["returned"], json!(["l", ["i0", "i1", "i2"]]), "{done}");
    }

    /// The module cut the list before the engine sorted it: the top two
    /// of its three records are not the walk's top two.
    #[test]
    fn a_cut_walk_the_engine_sorts_fails_though_its_limit_is_met() {
        let done = walk_cut("src-[c:Ceiling ORDER BY c.Other LIMIT 2]->");
        let error = &done["failed"]["error"];
        assert_eq!(error["code"], json!("MOVENG_WALK_CUT"), "{done}");
        let message = error["message"].as_str().unwrap();
        assert!(message.ends_with("The module cut the list before the engine could sort it by the walk's ORDER BY: narrow the WHERE until the records fit under the ceiling."), "{message}");
    }

    /// The module pages in the walk's order (its natural order), so its
    /// first records are the walk's first.
    #[test]
    fn a_cut_walk_the_module_sorts_passes_with_its_limit_met() {
        let done = walk_cut("src-[c:Ceiling ORDER BY c.N LIMIT 2]->");
        assert_eq!(done["result"]["returned"], json!(["l", ["i0", "i1"]]), "{done}");
    }

    /// A date the edge declares as its natural order is the module's own
    /// order like any other field: a walk in that order and direction passes
    /// with its LIMIT met, and one in the other direction fails by name.
    #[test]
    fn a_cut_walk_in_a_declared_date_order_passes_and_in_another_fails() {
        let done = walk_cut("src-[c:DatedCeiling ORDER BY c.At LIMIT 2]->");
        assert_eq!(done["result"]["returned"], json!(["l", ["i0", "i1"]]), "{done}");
        let done = walk_cut("src-[c:NewestCeiling ORDER BY c.At DESC LIMIT 2]->");
        assert_eq!(done["result"]["returned"], json!(["l", ["i0", "i1"]]), "{done}");
        for walk in ["src-[c:DatedCeiling ORDER BY c.At DESC LIMIT 2]->", "src-[c:NewestCeiling ORDER BY c.At LIMIT 2]->"] {
            let done = walk_cut(walk);
            let error = &done["failed"]["error"];
            assert_eq!(error["code"], json!("MOVENG_WALK_CUT"), "{walk}: {done}");
            assert!(error["message"].as_str().unwrap().ends_with("The module cut the list before the engine could sort it by the walk's ORDER BY: narrow the WHERE until the records fit under the ceiling."), "{walk}: {done}");
        }
    }

    /// The engine's own WHERE left fewer than the LIMIT of the records
    /// before the cut.
    #[test]
    fn a_cut_walk_whose_engine_where_leaves_fewer_than_its_limit_fails() {
        let done = walk_cut("src-[c:Ceiling WHERE c.N > 1 LIMIT 2]->");
        assert_eq!(done["failed"]["error"]["code"], json!("MOVENG_WALK_CUT"), "{done}");
        let done = walk_cut("src-[c:Ceiling WHERE c.N >= 1 LIMIT 2]->");
        assert_eq!(done["result"]["returned"], json!(["l", ["i1", "i2"]]), "{done}");
    }

    /// `body` as the one function's, run against the module that pages.
    fn run_body(body: &str) -> Json {
        let source = format!("import {{ crm }} from adapters\nsrc = crm()\nfunction Go() {{\n{body}\n}}");
        drive_module(&source, Module { paged: true, honours: false, carries: Carries::Nothing }).done
    }

    /// A walk inside an expression reads the module's pages as a block's
    /// head does, so a cut there fails by name too.
    #[test]
    fn an_expression_walk_the_module_cut_fails_by_name() {
        let done = run_body("  return src-[c:Ceiling]->.Id");
        assert_eq!(done["failed"]["error"]["code"], json!("MOVENG_WALK_CUT"), "{done}");
        let done = run_body("  return src-[c:Ceiling LIMIT 2]->.Id");
        assert_eq!(done["result"]["returned"], json!(["l", ["i0", "i1"]]), "{done}");
    }

    /// `body` run against the module that pages, under `limits`.
    fn run_body_limited(body: &str, limits: Json) -> Driven {
        let source = format!("import {{ crm }} from adapters\nsrc = crm()\nfunction Go() {{\n{body}\n}}");
        drive_limited(&source, Module { paged: true, honours: false, carries: Carries::Nothing }, limits)
    }

    /// An EXISTS that nothing settles true over a list its module cut fails
    /// by name: the records past the cut might have held.
    #[test]
    fn an_exists_over_a_list_the_module_cut_fails_by_name() {
        let done = run_body("  return EXISTS(src-[c:Ceiling WHERE c.N > 50]->)");
        assert_eq!(done["failed"]["error"]["code"], json!("MOVENG_WALK_CUT"), "{done}");
    }

    /// The first record that holds settles an EXISTS true: no page past it
    /// is asked for, and a cut list is no failure once it is settled.
    #[test]
    fn an_exists_is_true_at_the_first_record_that_holds() {
        let driven = run_body_limited("  return EXISTS(src-[c:Items WHERE c.N == 5]->)", json!({}));
        assert_eq!(driven.done["result"]["returned"], json!(true), "{}", driven.done);
        assert_eq!(driven.pages.get("Items"), Some(&1), "{:?}", driven.pages);
        let driven = run_body_limited("  return EXISTS(src-[c:Items]-> WHERE c.N == 150)", json!({}));
        assert_eq!(driven.done["result"]["returned"], json!(true), "{}", driven.done);
        assert_eq!(driven.pages.get("Items"), Some(&2), "{:?}", driven.pages);
        let done = run_body("  return EXISTS(src-[c:Ceiling WHERE c.N == 1]->)");
        assert_eq!(done["result"]["returned"], json!(true), "{done}");
    }

    /// Nothing holds and the module did not cut the list: false.
    #[test]
    fn an_exists_that_nothing_settles_over_a_whole_list_is_false() {
        let driven = run_body_limited("  return EXISTS(src-[c:Items WHERE c.N > 5000]->)", json!({}));
        assert_eq!(driven.done["result"]["returned"], json!(false), "{}", driven.done);
        assert_eq!(driven.pages.get("Items"), Some(&(1000 / PAGE)), "{:?}", driven.pages);
    }

    /// The records an EXISTS keeps for its next hop are held to the list
    /// limit, as a walk's are.
    #[test]
    fn the_records_an_exists_holds_for_its_next_hop_count_toward_the_list_limit() {
        let driven = run_body_limited("  return EXISTS(src-[g:Groups]->-[c:Members WHERE c.N > 5000]->)", json!({ "maxCollectionItems": 1 }));
        assert_eq!(driven.done["failed"]["error"]["code"], json!("MOVENG_LIMIT_COLLECTION_SIZE"), "{}", driven.done);
        let driven = run_body_limited("  return EXISTS(src-[g:Groups]->-[c:Members WHERE c.N > 5000]->)", json!({ "maxCollectionItems": 2 }));
        assert_eq!(driven.done["result"]["returned"], json!(false), "{}", driven.done);
    }

    /// A LIMIT a cut walk passes by is a finite number of zero or more: a
    /// negative one, which `kept >= limit` would always meet, is none.
    #[test]
    fn a_cut_walk_passes_only_by_a_limit_of_zero_or_more() {
        assert!(!super::limit_met(Some(-1.0), 0));
        assert!(!super::limit_met(Some(f64::NAN), 3));
        assert!(!super::limit_met(Some(f64::INFINITY), 3));
        assert!(!super::limit_met(None, 3));
        assert!(super::limit_met(Some(0.0), 0));
        assert!(super::limit_met(Some(2.0), 3));
        let done = walk_cut("src-[c:Ceiling LIMIT 0]->");
        assert_eq!(done["result"]["returned"], json!(["l", []]), "{done}");
        // The grammar has no negative LIMIT: `-1` is not digits.
        let done = walk_cut("src-[c:Ceiling LIMIT -1]->");
        assert!(done["failed"]["error"]["message"].as_str().unwrap().contains("Expected ']' to close the hop"), "{done}");
    }

    #[test]
    fn a_limit_not_met_at_the_cut_fails() {
        let done = walk_cut("src-[c:Ceiling LIMIT 5]->");
        assert_eq!(done["failed"]["error"]["code"], json!("MOVENG_WALK_CUT"), "{done}");
    }

    #[test]
    fn a_limited_walk_answers_what_reading_everything_answers_and_stops_only_where_that_is_sure() {
        let all = 1000 / PAGE;
        let rows: [(&str, &str, usize, &str); 15] = [
            ("src-[c:Items WHERE c.Keep == true LIMIT 5]->", "Items", 1, "no ORDER BY: the module's order is kept"),
            ("src-[c:Items WHERE c.Keep == true ORDER BY c.N LIMIT 5]->", "Items", 1, "the natural order, a number, its direction"),
            ("src-[c:Items WHERE c.Keep == true ORDER BY c.N DESC LIMIT 5]->", "Items", all, "the natural order's field, the other direction"),
            ("src-[c:Named WHERE c.Keep == true ORDER BY c.Name LIMIT 5]->", "Named", all, "the natural order is text"),
            ("src-[c:Items WHERE c.Keep == true ORDER BY c.Other LIMIT 5]->", "Items", all, "another field"),
            ("src-[c:Items WHERE c.Keep == true ORDER BY c.N]->", "Items", all, "no LIMIT"),
            ("src-[c:Items WHERE c.Keep == true ORDER BY c.N LIMIT 500]->", "Items", all, "a LIMIT past the matches"),
            ("src-[c:Exact WHERE c.Keep == true ORDER BY c.N LIMIT 5]->", "Exact", 1, "the LIMIT is sent and the module ignores it: the engine's cut answers alike"),
            ("src-[c:Tied WHERE c.Keep == true ORDER BY c.N LIMIT 10]->", "Tied", 1, "ties straddle the cut and the next page"),
            ("src-[c:Items WHERE c.Keep == true ORDER BY c.N LIMIT 15]->", "Items", 2, "the LIMIT met on the second page"),
            ("src-[c:Dated ORDER BY c.At LIMIT 1]->", "Dated", all, "the natural order is a date whose strings the engine sorts as text"),
            ("src-[c:Backwards WHERE c.Keep == true ORDER BY c.N DESC LIMIT 5]->", "Backwards", 1, "the natural order descending, ORDER BY descending"),
            ("src-[c:Backwards WHERE c.Keep == true ORDER BY c.N LIMIT 5]->", "Backwards", all, "the natural order descending, ORDER BY ascending"),
            ("src-[c:Gappy ORDER BY c.N LIMIT 5]->", "Gappy", all, "the order field may be absent: an empty key sorts last"),
            ("src-[c:Items WHERE c.Keep == true ORDER BY c.N LIMIT 0]->", "Items", 1, "a LIMIT of zero asks for the first page and stops after it"),
        ];
        for (walk, edge, asked, why) in rows {
            let (paged, pages, blocks) = run(walk, true);
            let (whole, _, unpaged) = run(walk, false);
            assert_eq!(paged, whole, "{why}: {walk}");
            assert_eq!(pages.get(edge).copied().unwrap_or(0), asked, "{why}: {walk}");
            // The block's trace entry says how many pages its head read.
            assert_eq!(blocks[0]["pages"], json!(asked), "{why}: {walk}");
            assert!(unpaged[0].get("pages").is_none(), "{why}: {walk}");
        }
        assert_eq!(run(rows[0].0, true).0, ids(&[0, 10, 20, 30, 40]));
        assert_eq!(run(rows[2].0, true).0, ids(&[990, 980, 970, 960, 950]));
        assert_eq!(run(rows[4].0, true).0, ids(&[990, 980, 970, 960, 950]), "Other runs against N");
        assert_eq!(run(rows[3].0, true).0, ids(&[500, 510, 520, 530, 540]), "the engine's text order puts the capitals first");
        assert_eq!(run(rows[10].0, true).0, ids(&[1]), "the engine's text order puts a half second before the whole one");
        assert_eq!(run(rows[11].0, true).0, ids(&[0, 10, 20, 30, 40]), "the order is descending in N, the module pages it so");
        assert_eq!(run(rows[13].0, true).0, ids(&[0, 1, 2, 4, 5]), "a record with no N sorts last");
        assert!(run(rows[14].0, true).0.is_empty());
    }

    /// A list the engine holds whole is sorted by the engine's own
    /// comparison, whatever the module's order was: a module's text or dates
    /// can order differently, and the engine's answer is the one a program
    /// is written against.
    #[test]
    fn a_walk_over_a_whole_list_is_sorted_by_the_engine() {
        let rows: [(&str, Vec<usize>); 4] = [
            ("src-[c:Named ORDER BY c.Name LIMIT 5]->", vec![500, 501, 502, 503, 504]),
            ("src-[c:Named WHERE c.Keep == true ORDER BY c.Name LIMIT 5]->", vec![500, 510, 520, 530, 540]),
            ("src-[c:Dated ORDER BY c.At LIMIT 3]->", vec![1, 0, 3]),
            ("src-[c:Dated WHERE c.Id != \"i1\" ORDER BY c.At LIMIT 3]->", vec![0, 3, 2]),
        ];
        for (walk, expected) in rows {
            for paged in [true, false] {
                assert_eq!(run(walk, paged).0, ids(&expected), "paged {paged}: {walk}");
            }
        }
    }

    /// A list the module cut is not held whole, so the engine's sort would
    /// pick from the records before the cut only: the module's order stands
    /// and the first N are taken, though the engine's comparison would put
    /// the half second before the whole one.
    #[test]
    fn a_walk_over_a_list_the_module_cut_keeps_the_modules_order() {
        let done = walk_cut("src-[c:HalvesCeiling ORDER BY c.At LIMIT 2]->");
        assert_eq!(done["result"]["returned"], json!(["l", ["i0", "i1"]]), "{done}");
    }

    /// An edge declared to hold one record fails a run that reads two of
    /// them; a LIMIT of one must not hide the second behind a page the
    /// engine no longer asks for.
    #[test]
    fn an_edge_that_declares_a_count_is_read_whole_so_its_check_still_fails() {
        for walk in ["src-[g:Groups]->-[c:Latest ORDER BY c.N LIMIT 1]->", "src-[g:Groups]->-[c:Latest ORDER BY c.N]->", "src-[g:Groups]->-[c:Latest LIMIT 1]->"] {
            for paged in [true, false] {
                let (done, pages, _) = drive(&go(walk), paged, false);
                let said = done.to_string();
                assert!(said.contains("the module declares the edge holds exactly one record"), "paged {paged}: {walk}: {said}");
                if paged {
                    assert_eq!(pages.get("Latest"), Some(&2), "both pages of the first group's edge were read: {walk}");
                }
            }
        }
    }

    /// Two walks at the same time each say the pages they read themselves.
    #[test]
    fn walks_running_at_once_count_their_own_pages() {
        let source = "import { crm } from adapters\nsrc = crm()\nfunction Go() {\n  r = all(\n    () => {\n      a = src-[c:Items ORDER BY c.N LIMIT 150]-> {\n        return c.Id\n      }\n      return a\n    },\n    () => {\n      b = src-[d:Items ORDER BY d.N LIMIT 50]-> {\n        return d.Id\n      }\n      return b\n    }\n  )\n  return r\n}";
        let (done, pages, blocks) = drive(source, true, false);
        assert_eq!(pages.get("Items"), Some(&3), "two pages and one: {done}");
        let mut each: Vec<u64> = blocks.iter().filter_map(|block| block["pages"].as_u64()).collect();
        each.sort();
        assert_eq!(each, vec![1, 2], "{blocks:?}");
    }

    /// A module sent the `LIMIT` either ends its own pages or pages on with
    /// every page cut to it; the engine's stop answers what reading
    /// everything answers either way. The module that honours it here cuts
    /// each page to the kept records, at most N, and offers the next page.
    #[test]
    fn a_limit_sent_to_the_module_changes_no_answer_and_the_engine_still_stops() {
        let rows: [(&str, bool, usize, &str); 5] = [
            ("src-[c:Exact WHERE c.Keep == true ORDER BY c.N LIMIT 5]->", true, 1, "honoured per page, met on the first page"),
            ("src-[c:Exact WHERE c.Keep == true ORDER BY c.N LIMIT 15]->", true, 2, "honoured per page, a cut that does not bite, met on the second"),
            ("src-[c:Exact WHERE c.Keep == true ORDER BY c.N LIMIT 500]->", true, 10, "honoured per page, a LIMIT past the matches"),
            ("src-[c:Exact WHERE c.Keep == true ORDER BY c.N LIMIT 15]->", false, 2, "ignored, ten kept a page, met on the second"),
            ("src-[c:Exact WHERE c.Keep == true LIMIT 5]->", true, 1, "honoured per page, no ORDER BY"),
        ];
        for (walk, honours, asked, why) in rows {
            let (stopped, pages, _) = run_as(walk, true, honours);
            let (whole, _, _) = run(walk, false);
            assert_eq!(stopped, whole, "{why}: {walk}");
            assert_eq!(pages.get("Exact").copied().unwrap_or(0), asked, "{why}: {walk}");
        }
    }

    /// Two paths through a first hop: each path's fetch has its own count.
    #[test]
    fn each_path_through_a_first_hop_stops_at_its_own_limit() {
        let walk = "src-[g:Groups]->-[c:Members WHERE c.Keep == true ORDER BY c.N LIMIT 5]->";
        let (paged, pages, blocks) = run(walk, true);
        let (whole, _, _) = run(walk, false);
        assert_eq!(paged, whole);
        assert_eq!(paged.len(), 10, "five off each group: {paged:?}");
        assert_eq!(pages.get("Members"), Some(&2), "one page off each group");
        assert_eq!(blocks[0]["pages"], json!(3), "the groups' page and one off each group");
    }

    /// A module whose first page fails fails the run under any LIMIT,
    /// zero included, as it does when every page is read.
    #[test]
    fn a_module_whose_first_page_fails_fails_the_run_under_every_limit() {
        for limit in ["", " LIMIT 0", " LIMIT 5"] {
            let walk = format!("src-[c:Refused ORDER BY c.N{limit}]->");
            let (done, _, _) = drive(&go(&walk), true, false);
            assert!(done.get("failed").is_some(), "{limit:?}: the run answered {done}");
        }
    }

    /// Every page read on behalf of a block's head is in that block's entry,
    /// whatever the head starts at: a node whose edge holds source records,
    /// or an expression naming one.
    #[test]
    fn a_block_counts_the_pages_read_past_a_node_and_for_its_root_expression() {
        let node_plane = "import { crm } from adapters\nsrc = crm()\nfunction Go() {\n  g = node { grp: src-[x:Groups]-> }\n  ids = g-[a:grp]->-[c:Members ORDER BY c.N LIMIT 150]-> {\n    return c.Id\n  }\n  return ids\n}";
        let (done, pages, blocks) = drive(node_plane, true, false);
        assert_eq!(pages.get("Members"), Some(&4), "two pages off each group: {done}");
        assert_eq!(blocks.last().unwrap()["pages"], json!(4), "{blocks:?}");
        let expression_root = "import { crm } from adapters\nsrc = crm()\nfunction Go() {\n  ids = FIRST(src-[g:Groups]->)-[c:Members ORDER BY c.N LIMIT 150]-> {\n    return c.Id\n  }\n  return ids\n}";
        let (done, pages, blocks) = drive(expression_root, true, false);
        assert_eq!(pages.get("Members"), Some(&2), "{done}");
        assert_eq!(blocks.last().unwrap()["pages"], json!(3), "the groups' page and two of the first group's: {blocks:?}");
    }
}
