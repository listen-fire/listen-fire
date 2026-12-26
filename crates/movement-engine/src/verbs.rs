//! The record verbs beside `write`: run.ts's `executeMatch`, `executeLink`,
//! `executeUnlinkStatement` and `executeDeleteStatement`, for records in a
//! system (a match among a node this run built is admission's to refuse):
//!
//! - `x = match crm-[c:companies WHERE …]-> { unique by (…) … }`: the first
//!   half of a write — the target, the fields, the identity, the shortlist
//!   narrowed by the target's WHERE, the rules and the judge — binding what
//!   it found (its data read whole where the adapter can), never writing. A
//!   miss binds absent and the block carries on;
//! - `link a -[:e]-> b` and `unlink a -[:e]-> b`: two records of one
//!   connection, each found as `write x { … }` finds its record (a write's
//!   handle, a walk's landing, the record a listen hands its function), the
//!   edge checked against the from side's type, then `linkRecords` /
//!   `unlinkRecords` under the edge's lock;
//! - `delete x`: the record a handle or a traversed record stands on,
//!   through `deleteRecord` under the record's lock.
//!
//! Each lands on the firing record as the TypeScript's does: a match's row
//! as a write's (`recordWrite`), a link's, an unlink's and a delete's pushed
//! as they are.

use std::rc::Rc;

use movement_parser::ast::{LinkExpression, LinkTarget, MatchExpression, UnlinkStatement, WriteTarget};

use crate::bindings::{Binding, Handle, Scope};
use crate::env;
use crate::js::{self, Js, JsObject};
use crate::run::{Failure, Run, Stop};
use crate::unique;
use crate::write::{Line, PositionTarget, RecordUse, Target, Verb, WriteRecord, Written, candidate_data, describe_binding, thrown};

fn merge_into(into: &mut JsObject, bag: &Js) {
    if let Js::Object(bag) = bag {
        for (k, v) in bag.entries() {
            into.set(k.clone(), v.clone());
        }
    }
}

/// A handle's write origin, summarised: the provenance a link's or a
/// delete's row carries for it (`summariseTrail(handleTrail(handle))`).
fn handle_provenance(handle: &Handle) -> Js {
    match handle.record().get("origin") {
        Js::Undefined => Js::array(vec![]),
        origin => Js::array(vec![crate::run::summarise(&origin)]),
    }
}

/// `edgeLock`.
fn edge_lock_name(adapter_type: &str, from_id: &Js, edge: &str, to_id: &Js) -> String {
    format!(
        "edge {} {} {} {}",
        js::json_quote(adapter_type),
        unique::lock_part(from_id),
        js::json_quote(edge),
        unique::lock_part(to_id)
    )
}

fn endpoint(record_type: &str, external_id: &Js) -> Js {
    env::object_of(vec![("recordType", Js::str(record_type)), ("externalId", external_id.clone())])
}

/// One edge between two records of one system, as `linkRecords` and
/// `unlinkRecords` are handed it.
struct Edge {
    adapter: Rc<crate::write::TargetAdapter>,
    name: String,
    from_type: String,
    from_id: Js,
    to_type: String,
    to_id: Js,
}

/// `MatchMissPolicy`: what a match that found nothing does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnMiss {
    /// The name binds absent and the block carries on.
    Absent,
    /// A link's body (`link a -[:e]-> { match body }`, which the checker
    /// refuses): the enclosing scope ends quietly (`ScopeEndedQuietly`: a
    /// fan-out's iteration skips, the movement's body stops, nothing fails).
    EndScope,
}

/// A match's target as the author wrote it (`describeMatchTarget`).
pub(crate) fn describe_match_target(m: &MatchExpression) -> String {
    let spell = |path: &movement_parser::ast::PathHead| {
        let root = match &path.root {
            Some(movement_parser::ast::PathRoot::Name { name }) => name.as_str(),
            _ => "",
        };
        format!("{root}{}", path.hops_raw)
    };
    match &m.target {
        WriteTarget::Linked { path, .. } => spell(path),
        WriteTarget::Tuple { paths, .. } => format!("({})", paths.iter().map(spell).collect::<Vec<_>>().join(", ")),
        WriteTarget::Position { .. } => String::new(),
    }
}

/// `{ ...a, ...b }` of two bags: `b`'s own keys laid over `a`'s.
fn spread_over(base: &Js, over: &Js) -> JsObject {
    let mut merged = match base {
        Js::Object(object) => JsObject::clone_of(object),
        _ => JsObject::new(),
    };
    merge_into(&mut merged, over);
    merged
}

/// `Object.keys(fresh)`, which throws JavaScript's TypeError of nothing.
fn fresh_keys(fresh: &Js) -> Result<Vec<String>, Failure> {
    match fresh {
        Js::Object(object) => Ok(object.entries().iter().map(|(k, _)| k.clone()).collect()),
        Js::Null | Js::Undefined => Err(Failure::Engine { class: crate::eval::ErrorClass::TypeError, message: "Cannot convert undefined or null to object".into() }),
        _ => Ok(Vec::new()),
    }
}

/// `ResolvedLinkStatement`: the edge, and the write origin of each record
/// it joins (an empty trail for a record the run read).
struct LinkPlan {
    edge: Edge,
    from_provenance: Js,
    to_provenance: Js,
}

/// A link's end: the record, found as an update finds its record, and its
/// write origin.
struct LinkEnd {
    record: PositionTarget,
    provenance: Js,
}

impl Run<'_> {
    /// `missed`: a match that found nothing binds absent, or ends the
    /// enclosing scope. Under `Absent`, a judge that never answered leaves a
    /// warning: "not found" is then a guess, and a program that creates on
    /// absent would duplicate.
    pub(crate) fn missed(&self, on_miss: OnMiss, binding_name: Option<&str>, scope: &Scope, reason: String, judge_unavailable: Option<String>) -> Result<Binding, Stop> {
        match on_miss {
            OnMiss::Absent => {
                if judge_unavailable.is_some() {
                    self.trace(crate::trace::TraceEntry::Warning {
                        code: "MOVENG_MATCH_JUDGE_UNAVAILABLE".into(),
                        message: Some(format!("{reason}; the judge was unavailable, so the match was treated as finding nothing")),
                    });
                }
                let absent = Binding::Value(env::ValueBinding { value: Js::Null, trail: None, many: false });
                if let Some(name) = binding_name {
                    scope.declare(name, absent.clone());
                }
                Ok(absent)
            }
            OnMiss::EndScope => Err(Stop::EndedQuietly),
        }
    }

    /// `executeMatch`: the record found, bound as a handle (and returned:
    /// a link body links it).
    pub(crate) async fn match_record(&self, m: &MatchExpression, binding_name: Option<&str>, scope: &Rc<Scope>, on_miss: OnMiss) -> Result<Binding, Stop> {
        if let Some((target, own)) = self.bound_target_roots(&m.target, scope).await? {
            let rooted = MatchExpression { target, ..m.clone() };
            let found = Box::pin(self.match_record(&rooted, binding_name, &own, on_miss)).await?;
            if let Some(name) = binding_name {
                scope.declare(name, found.clone());
            }
            return Ok(found);
        }
        let at = format!("match {}", describe_match_target(m));
        // Among the landings of a node this run built.
        if let WriteTarget::Linked { path, .. } = &m.target
            && let Some(movement_parser::ast::PathRoot::Name { name }) = &path.root
            && let Some(Binding::Node(node)) = scope.resolve(name)
        {
            return self.local_match(m, path, node, binding_name, scope, &at, on_miss).await;
        }
        let resolved = self.write_target(&m.target, scope, Verb::Match).await?;
        let lines: Vec<Line> = m.fields.iter().map(Line::of).collect();
        let evaluated = self.write_fields(&lines, &resolved, scope).await?;
        let handle_type = crate::write::discriminated_handle_type(resolved.graph.as_ref().and_then(|g| g.schema.as_ref()), &resolved.record_type, &evaluated.fields).map_err(thrown)?;
        let target = Target { handle_type, ..resolved };
        let identity = self.unique_by_identity(&m.unique_by, &target)?;
        let native = unique::get(&evaluated.descriptor, "uniquenessConstraints");
        let constraints = unique::merge(&native, identity.branches.clone());
        let resolve_record = self.identity_record(&evaluated.fields, &identity.overlay, &constraints, &target);
        let (matched, judge_unavailable) = self.resolve_identity(&target, &evaluated.fields, &resolve_record, &constraints, &identity.narrowings, scope).await?;
        let Some(matched) = matched else {
            let unavailable = judge_unavailable.as_ref().map(|j| format!(" (judge unavailable: {j})")).unwrap_or_default();
            let reason = format!("{at}: no existing {} matched{unavailable}", target.record_type);
            return self.missed(on_miss, binding_name, scope, reason, judge_unavailable);
        };
        let adapter = &target.adapter;
        let external_id = unique::get(&matched, "externalId");
        let mut data = candidate_data(&matched);
        if adapter.has("readRecord") {
            let current = self.read_record(adapter, &target.record_type, &external_id).await?;
            if current.truthy() {
                merge_into(&mut data, &current);
            }
        }
        let record_type = target.handle_type.clone().unwrap_or_else(|| target.record_type.clone());
        let mut record = JsObject::new();
        record.set("kind".into(), Js::str("match"));
        record.set("adapterType".into(), Js::str(adapter.adapter_type.clone()));
        record.set("recordType".into(), Js::str(record_type));
        // Nothing was created and nothing was sent, so nothing was committed.
        record.set("created".into(), Js::Bool(false));
        record.set("committed".into(), Js::Bool(false));
        record.set("externalId".into(), external_id);
        record.set("writtenValues".into(), Js::object(JsObject::new()));
        record.set("resultData".into(), Js::object(data));
        record.set("provenance".into(), Js::object(JsObject::new()));
        Ok(Binding::Handle(self.record_write(Written::plain(Js::object(record)), crate::write::Recorded { binding_name, scope, target: &target, provenance: &[], into: None })))
    }

    /// `interpretRefresh`: re-fetch the record behind a write handle or a
    /// traversed record by its id and move its field snapshot to now, for
    /// every holder of it (the TypeScript mutates the record in place, so
    /// the run's result and a park see the move too). A handle with no id (a
    /// rehearsal's) has nothing to move, nor has a record a rehearsal
    /// created (the id its host minted names nothing in the system); a
    /// record the system deleted fails the run (F22).
    pub(crate) async fn refresh(&self, name: &str, scope: &Rc<Scope>) -> Result<(), Stop> {
        let at = format!("refresh {name}");
        let Some(binding) = scope.resolve(name) else {
            return Err(thrown(Failure::engine("MOVENG_RUNTIME", format!("{at}: '{name}' is not in scope"))));
        };
        match binding {
            Binding::Handle(handle) => {
                let record = handle.record();
                let external_id = record.get("externalId");
                let rehearsed_create = matches!(record.get("created"), Js::Bool(true)) && matches!(record.get("committed"), Js::Bool(false));
                if matches!(external_id, Js::Undefined) || rehearsed_create {
                    return Ok(());
                }
                let record_type = record.get("recordType");
                let adapter_type = match record.get("adapterType") {
                    Js::String(text) => text.into_string(),
                    other => other.to_text().unwrap_or_default(),
                };
                // `resolveAdapterFn({ adapterType, role: 'source' })`: the
                // system's adapter, by its type alone.
                let resolved = self
                    .resolve_adapter(&crate::host::ResolveAdapter { adapter_type: adapter_type.clone(), credentials_id: None, construction_args: None, role: crate::host::Role::Source, dry_run: false })
                    .await
                    .map_err(thrown)?
                    .unwrap_or(serde_json::Value::Null);
                let instance = crate::host::instance_of(&resolved).ok_or_else(|| thrown(Failure::engine("MOVENG_RUNTIME", format!("adapters.resolve answered {resolved}"))))?;
                let snapshot = spread_over(&Js::object(spread_over(&record.get("foundData"), &record.get("resultData"))), &record.get("writtenValues"));
                let resolved_type = resolved.get("adapterType").and_then(serde_json::Value::as_str).unwrap_or(&adapter_type).to_string();
                let fresh = self.refetch(&instance, &resolved_type, None, &record_type, &external_id, &Js::object(snapshot), &at).await?;
                // `applyRefreshToHandle`: the result data moves on, and a
                // written field the fresh record names moves with it.
                let keys = fresh_keys(&fresh).map_err(thrown)?;
                let Js::Object(object) = &record.object else { unreachable!("a write record is an object") };
                let mut object = JsObject::clone_of(object);
                object.set("resultData".into(), Js::object(spread_over(&record.get("resultData"), &fresh)));
                if let Js::Object(written) = record.get("writtenValues") {
                    let mut written = JsObject::clone_of(&written);
                    for key in keys {
                        if written.get(&key).is_some() {
                            written.set(key.clone(), js::object_property(match &fresh { Js::Object(f) => f, _ => unreachable!("keys come of an object") }, &key));
                        }
                    }
                    object.set("writtenValues".into(), Js::object(written));
                }
                let moved = Rc::new(WriteRecord { object: Js::object(object) });
                self.replace_write(&record, moved.clone());
                handle.move_to(moved, handle.old());
                Ok(())
            }
            Binding::Landed(landed) => {
                let position = landed.position();
                let record_type = crate::traverse::record_type(&position);
                let (true, Some(record_type)) = (crate::traverse::is_stable(&position), record_type) else {
                    return Err(thrown(Failure::engine("MOVENG_RUNTIME", format!("{at}: '{name}' is not a stable record with an id — nothing to re-fetch"))));
                };
                let external_id = crate::traverse::record_id(&position);
                let snapshot = match crate::traverse::position_data(&position) {
                    data @ Js::Object(_) => data,
                    _ => Js::object(JsObject::new()),
                };
                let fresh = self.refetch(&landed.read.instance, &landed.read.adapter_type, Some(landed.as_ref()), &Js::str(record_type), &external_id, &snapshot, &at).await?;
                // `applyRefreshToPosition`: the inline data moves on.
                let Js::Object(object) = &position else { unreachable!("a stable position is an object") };
                let mut moved = JsObject::clone_of(object);
                let identity = unique::get(&position, "identity");
                let Js::Object(identity) = &identity else { unreachable!("a stable position has an identity") };
                let mut identity = JsObject::clone_of(identity);
                identity.set("data".into(), Js::object(spread_over(&crate::traverse::position_data(&position), &fresh)));
                moved.set("identity".into(), Js::object(identity));
                landed.set_position(Js::object(moved));
                // A field the module could not read stays so, its value as
                // answered, unless the refreshed answer carries a value for it
                // (by its name, or the id its module keys it by).
                let read_as = match landed.declared_record() {
                    Some(declared) => Some(declared),
                    None => crate::traverse::surface_type(&landed.position(), &landed.read).map(|stamp| crate::stamp::stamp_key(landed.read.graph.schema.as_ref(), &stamp)).transpose().map_err(thrown)?,
                };
                let declared = landed.read.graph.schema.as_ref().zip(read_as).and_then(|(schema, read_as)| schema.positions.get(&read_as)?.field_ids.clone());
                landed.read_again(|name| {
                    let id = declared.as_ref().and_then(|ids| ids.get(name)).map(String::as_str);
                    [Some(name), id].into_iter().flatten().any(|key| !unique::get(&fresh, key).is_nullish())
                });
                Ok(())
            }
            other => Err(thrown(Failure::engine("MOVENG_RUNTIME", format!("{at}: '{name}' is {}, not a re-fetchable record", describe_binding(&other))))),
        }
    }

    /// `refetchForRefresh`: `readRecord` where the adapter has it (null is a
    /// deleted record, which fails the run), else each snapshot field read
    /// through `getFieldValue` at a probe position carrying the snapshot as
    /// its data — through the graph's read wrapper for a traversed record,
    /// read as `landed` is (its type, and the fields its module could not
    /// read, which are read as answered and never filled).
    #[allow(clippy::too_many_arguments)]
    async fn refetch(&self, instance: &crate::host::Instance, adapter_type: &str, landed: Option<&crate::bindings::Landed>, record_type: &Js, external_id: &Js, snapshot: &Js, at: &str) -> Result<Js, Stop> {
        if instance.has("readRecord") {
            let args = env::object_of(vec![("recordType", record_type.clone()), ("externalId", external_id.clone())]);
            let fresh = self.call_adapter(instance, "readRecord", args).await.map_err(thrown)?;
            if !matches!(fresh, Js::Null | Js::Object(_)) {
                return Err(thrown(Failure::host_answer("adapters.call readRecord", "the record's data as an object, or null once deleted", &fresh)));
            }
            if matches!(fresh, Js::Null) {
                let id = external_id.to_text().unwrap_or_default();
                return Err(thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!("{at}: record '{id}' no longer exists in '{adapter_type}' — it was deleted, so its snapshot can't be refreshed"),
                )));
            }
            return Ok(fresh);
        }
        let probe = env::object_of(vec![
            ("adapterType", Js::str(adapter_type)),
            ("recordType", record_type.clone()),
            ("identity", env::object_of(vec![("kind", Js::str("stable")), ("recordId", external_id.clone()), ("data", snapshot.clone())])),
        ]);
        let mut fresh = JsObject::new();
        for field in fresh_keys(snapshot).map_err(thrown)? {
            let value = match landed {
                Some(landed) => {
                    let probe = crate::bindings::Landed::new(probe.clone(), None, landed.read.clone()).unread(landed.unread_fields());
                    probe.declare(landed.declared());
                    self.landed_field(&probe, &field).await.map_err(thrown)?.value
                }
                None => self.call_adapter_at(instance, "getFieldValue", &probe, vec![("fieldId", Js::str(field.clone()))]).await.map_err(thrown)?,
            };
            fresh.set(field, value);
        }
        Ok(Js::object(fresh))
    }

    /// `readRecord {recordType, externalId}`.
    async fn read_record(&self, adapter: &crate::write::TargetAdapter, record_type: &str, external_id: &Js) -> Result<Js, Stop> {
        let read = env::object_of(vec![("recordType", Js::str(record_type)), ("externalId", external_id.clone())]);
        self.store_call(adapter, "readRecord", read).await.map_err(thrown)
    }

    /// `executeLink`.
    pub(crate) async fn link(&self, link: &LinkExpression, binding_name: Option<&str>, scope: &Rc<Scope>) -> Result<(), Stop> {
        if let Some(Binding::Node(node)) = scope.resolve(&link.from) {
            return match &link.to {
                LinkTarget::Match { .. } => Err(thrown(Failure::unsupported(
                    &format!("link {} -[:{}]-> {{ … }} on a node this run built", link.from, link.edge),
                    "the body would find among what the edge already holds — the checker should have caught this",
                ))),
                LinkTarget::Handle { name } => self.append_landing(&link.from, &link.edge, name, &node, scope),
            };
        }
        let (to_name, to) = match &link.to {
            LinkTarget::Match { r#match, .. } => {
                // The checker refuses this form, so a miss here always ends
                // the scope.
                let found = self.match_record(r#match, binding_name, scope, OnMiss::EndScope).await?;
                (binding_name.unwrap_or("{ … }").to_string(), Some(found))
            }
            LinkTarget::Handle { name } => (name.clone(), scope.resolve(name)),
        };
        let at = format!("link {} -[:{}]-> {to_name}", link.from, link.edge);
        let plan = self.link_plan(&link.from, &link.edge, &to_name, to, scope, &at).await?;
        if !plan.edge.adapter.has("linkRecords") {
            return Err(thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!(
                    "{at}: the '{}' adapter cannot link two existing records (no linkRecords capability) — express the relationship as a linked write (write {}-[:{}]-> {{ … }}) instead",
                    plan.edge.adapter.adapter_type, link.from, link.edge
                ),
            )));
        }
        let linked = self.edge_call(&plan.edge, "linkRecords").await?;
        self.trace_edge_warnings(&plan.edge, &linked);
        self.record_link(&plan, "link", unique::get(&linked, "created"));
        Ok(())
    }

    /// `executeUnlinkStatement`.
    pub(crate) async fn unlink(&self, statement: &UnlinkStatement, scope: &Rc<Scope>) -> Result<(), Stop> {
        let at = format!("unlink {} -[:{}]-> {}", statement.from, statement.edge, statement.to);
        let plan = self.link_plan(&statement.from, &statement.edge, &statement.to, scope.resolve(&statement.to), scope, &at).await?;
        if !plan.edge.adapter.has("unlinkRecords") {
            return Err(thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!(
                    "{at}: the '{}' adapter cannot sever a link between two existing records (no unlinkRecords capability)",
                    plan.edge.adapter.adapter_type
                ),
            )));
        }
        let unlinked = self.edge_call(&plan.edge, "unlinkRecords").await?;
        self.trace_edge_warnings(&plan.edge, &unlinked);
        self.record_link(&plan, "unlink", unique::get(&unlinked, "removed"));
        Ok(())
    }

    /// `linkRecords` / `unlinkRecords {from, edgeName, to, mutationContext}`
    /// under the edge's lock.
    async fn edge_call(&self, edge: &Edge, method: &str) -> Result<Js, Stop> {
        let lock = edge_lock_name(&edge.adapter.adapter_type, &edge.from_id, &edge.name, &edge.to_id);
        let args = env::object_of(vec![
            ("from", endpoint(&edge.from_type, &edge.from_id)),
            ("edgeName", Js::str(edge.name.clone())),
            ("to", endpoint(&edge.to_type, &edge.to_id)),
            ("mutationContext", self.mutation_context.borrow().clone()),
        ]);
        self.with_locks(vec![crate::flow::LockRequest::exclusive(lock)], async { self.store_call(&edge.adapter, method, args).await.map_err(thrown) }).await
    }

    /// The warnings a link or unlink answered, under the from side's record.
    fn trace_edge_warnings(&self, edge: &Edge, answer: &Js) {
        self.trace_write_warnings(crate::write::WriteWarned { adapter: &edge.adapter, record_type: &edge.from_type, external_id: &edge.from_id, answer });
    }

    /// `recordLinkStatement`.
    fn record_link(&self, plan: &LinkPlan, kind: &str, changed: Js) {
        let edge = &plan.edge;
        let mut record = JsObject::new();
        record.set("kind".into(), Js::str(kind));
        record.set("adapterType".into(), Js::str(edge.adapter.adapter_type.clone()));
        record.set("recordType".into(), Js::str(edge.from_type.clone()));
        record.set("created".into(), changed);
        record.set("committed".into(), Js::Bool(!edge.adapter.dry));
        record.set("externalId".into(), edge.from_id.clone());
        record.set("writtenValues".into(), Js::object(JsObject::new()));
        record.set(
            "link".into(),
            env::object_of(vec![
                ("edgeName", Js::str(edge.name.clone())),
                ("toRecordType", Js::str(edge.to_type.clone())),
                ("toExternalId", edge.to_id.clone()),
            ]),
        );
        record.set(
            "provenance".into(),
            env::object_of(vec![("from", plan.from_provenance.clone()), ("to", plan.to_provenance.clone())]),
        );
        self.append_write(Rc::new(WriteRecord { object: Js::object(record) }));
    }

    /// `resolveLinkStatement`: two records of one connection, each found as
    /// `write x { … }` finds its record, the edge the from side's type
    /// declares (where the schema declares the type), and both records' ids.
    /// The from record's carried values are thrown away, as an update's are:
    /// a module may keep the edge as a field of it.
    async fn link_plan(&self, from_name: &str, edge: &str, to_name: &str, to: Option<Binding>, scope: &Rc<Scope>, at: &str) -> Result<LinkPlan, Stop> {
        let from_binding = self.record_in_scope(from_name, scope).map_err(thrown)?;
        let from = self.link_end(from_name, from_binding.clone(), at).await?;
        let to = self.link_end(to_name, self.record_of_binding(to).map_err(thrown)?, at).await?;
        let graph = from.record.graph.clone();
        // By the connection's name, the rule the check uses: a record a
        // resume restores holds its own copy of the connection it was read
        // through.
        if to.record.graph.name != graph.name {
            return Err(thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!(
                    "{at}: both ends must be records of one connection — '{from_name}' is a record of '{}' and '{to_name}' of '{}'",
                    graph.name, to.record.graph.name
                ),
            )));
        }
        let (from_type, to_type) = (from.record.target.record_type.clone(), to.record.target.record_type.clone());
        let from_key = crate::stamp::stamp_key(graph.schema.as_ref(), &from_type).map_err(thrown)?;
        let from_position = graph.schema.as_ref().and_then(|s| s.positions.0.get(&from_key));
        let declared = from_position.and_then(|p| p.edges.0.get(edge));
        if from_position.is_some() && declared.is_none() {
            return Err(thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("{at}: '{edge}' is not a declared edge of {from_type} — the edge resolves against the from-side's type"),
            )));
        }
        if let Some(declared) = declared
            && declared.polymorphic != Some(true)
            && !crate::is_test::is_of(graph.schema.as_ref(), &declared.target, &crate::stamp::stamp_key(graph.schema.as_ref(), &to_type).map_err(thrown)?)
        {
            return Err(thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("{at}: '{edge}' connects {from_type} to {}, but '{to_name}' is a {to_type} record", declared.target),
            )));
        }
        if let Some(Binding::Landed(landed)) = &from_binding {
            landed.void_carried();
        }
        let edge = Edge { adapter: from.record.target.adapter, name: edge.to_string(), from_type, from_id: from.record.external_id, to_type, to_id: to.record.external_id };
        Ok(LinkPlan { edge, from_provenance: from.provenance, to_provenance: to.provenance })
    }

    /// One end of a link: the record `binding` holds, as an update finds it.
    async fn link_end(&self, name: &str, binding: Option<Binding>, at: &str) -> Result<LinkEnd, Stop> {
        let provenance = match &binding {
            Some(Binding::Handle(handle)) => handle_provenance(handle),
            _ => Js::array(vec![]),
        };
        let record = self.position_target_of(name, binding, RecordUse::LinkEnd(at)).await?;
        Ok(LinkEnd { record, provenance })
    }

    /// `executeDeleteStatement`.
    pub(crate) async fn delete(&self, name: &str, scope: &Rc<Scope>) -> Result<(), Stop> {
        let at = format!("delete {name}");
        let binding = scope.resolve(name);
        let crate::write::PositionTarget { target, external_id, .. } = self.position_target(name, scope, RecordUse::Delete).await?;
        let adapter = &target.adapter;
        if !adapter.has("deleteRecord") {
            return Err(thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("{at}: the '{}' adapter cannot delete records (no deleteRecord capability)", adapter.adapter_type),
            )));
        }
        let args = env::object_of(vec![
            ("recordType", Js::str(target.record_type.clone())),
            ("externalId", external_id.clone()),
            ("mutationContext", self.mutation_context.borrow().clone()),
        ]);
        let lock = unique::record_lock_name(&adapter.adapter_type, &external_id);
        if let Some(Binding::Landed(landed)) = &binding {
            landed.void_carried();
        }
        let deleted = self.with_locks(vec![crate::flow::LockRequest::exclusive(lock)], async { self.store_call(adapter, "deleteRecord", args).await.map_err(thrown) }).await?;
        self.trace_write_warnings(crate::write::WriteWarned { adapter, record_type: &target.record_type, external_id: &external_id, answer: &deleted });
        let mut record = JsObject::new();
        record.set("kind".into(), Js::str("delete"));
        record.set("adapterType".into(), Js::str(adapter.adapter_type.clone()));
        record.set("recordType".into(), Js::str(target.record_type.clone()));
        record.set("created".into(), Js::Bool(false));
        record.set("committed".into(), Js::Bool(!adapter.dry));
        record.set("externalId".into(), external_id);
        record.set("writtenValues".into(), Js::object(JsObject::new()));
        let provenance = match &binding {
            Some(Binding::Handle(handle)) => env::object_of(vec![("record", handle_provenance(handle))]),
            _ => Js::object(JsObject::new()),
        };
        record.set("provenance".into(), provenance);
        self.append_write(Rc::new(WriteRecord { object: Js::object(record) }));
        Ok(())
    }
}
