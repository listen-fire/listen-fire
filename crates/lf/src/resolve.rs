//! Resolving a listen's earlier hops: a listen whose plan has a hop the host
//! resolves (`listen to f-[b:Boards WHERE b.Name == "Ops"]->-[:Notes]-> fire
//! a`) is watched on the records its earlier hops land on, its heads: the
//! last edge is polled or subscribed to once per head. listen-fire lists them
//! by reading the earlier hops, with their WHEREs, through the engine, as a
//! run's walk reads them, with no run row; and lists them again when they may
//! have changed:
//!
//! - every `membersChange`'s `relistEverySeconds` a resolved hop's module declares (the
//!   shortest), unless lf.yaml's `resolveEvery` names another for the
//!   connection: a `resolve_listen` work row;
//! - on any arrival on a resolved hop's own edge, when its module declares
//!   `membersChange: "pushed"`: listen-fire polls or subscribes to that edge
//!   for the listen itself (crate::edge_polls), and no row is armed for it;
//! - as a routing process opens, for a listen never resolved (an edited
//!   listen among them, or one whose connection is constructed otherwise:
//!   its plan and its connection name its pipeline, its state with it), or
//!   one whose last resolve failed;
//! - once another process's hold on it is let go or lapses, when a resolve
//!   met that hold (`arm_again`).
//!
//! A listen with none of these is resolved at open only, said once as it
//! opens. The store keeps the heads, and every process routing the listen
//! watches what it keeps, whichever process listed them; one process lists
//! a listen at a time, under a hold the store keeps. A head that drops out
//! loses its cursor, so one that comes back is watched from then, its
//! changes in between never replayed. A listen whose hops match more heads
//! than lf.yaml's `listenScopeLimit` is suspended, watched nowhere, until
//! they match fewer; one whose read fails keeps the heads it had. Either is
//! said, named, by `listen-fire listens`, and printed when it starts and
//! whenever it changes.

use std::collections::{BTreeMap, BTreeSet};

use movement_checker::types::position::shown_name;
use movement_parser::listen_plan::{HopJudged, ListenPlan, PlanHop};

use crate::credential_calls::CallOrigin;
use crate::json::{Js, Obj};
use crate::obj;
use crate::routing::Listen;
use crate::runs::{FileSet, Session, Walk};
use crate::store::iso;

/// A listen's re-resolution row in the work queue: its next resolve.
pub const RESOLVE_WORK_KIND: &str = "resolve_listen";

/// One record a listen's earlier hops land on, which its last edge is
/// watched under.
#[derive(Debug, Clone, PartialEq)]
pub struct Head {
    pub record_id: String,
    pub record_type: String,
    pub data: Js,
}

/// Why a listen's heads could not be listed.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolveFailure {
    /// `LISTEN_SCOPE_LIMIT`: a hop of it matches more records than lf.yaml's
    /// `listenScopeLimit`, `limit` (how many more is never read): its heads,
    /// or the records a hop reported per record hangs off, of the type
    /// `position`.
    OverLimit { limit: usize, position: String },
    /// `LISTEN_RESOLVE_FAILED`: the read did not answer.
    Read(String),
}

impl ResolveFailure {
    /// The line `listen-fire listens` shows, and listen-fire prints.
    pub fn line(&self, listen: &Listen) -> String {
        let named = format!("{}:{}", listen.file, listen.movement_name);
        match self {
            ResolveFailure::OverLimit { limit, position } => {
                format!("LISTEN_SCOPE_LIMIT: {named} matched more {position}s than its limit of {limit}; it is suspended until its filter matches fewer")
            }
            ResolveFailure::Read(why) => format!("LISTEN_RESOLVE_FAILED: {named} could not list the {}s it watches: {why}", position_of(listen)),
        }
    }
}

/// What a listen's last resolve came to, as the store keeps it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Resolution {
    /// The ids of the records its last edge is watched under: every process
    /// routing it watches these: none while it is suspended over its limit.
    pub heads: Vec<String>,
    /// When `heads` were listed; None: never. A failed read leaves it.
    pub resolved_at: Option<String>,
    /// Why its last resolve failed; None: it did not.
    pub failure: Option<String>,
    /// By edge, the ids of the records that edge is watched under for the
    /// listen when they are not its heads: for each resolved hop whose module
    /// reports its changes per record it hangs off (`membersChange: "pushed"`
    /// with `delivery: scope`, Airtable's `Tables` per base), those records;
    /// for a last edge scoped by an earlier hop (`scopedBy`, Airtable's
    /// `Changes` by `Bases`), the records that hop landed on. Kept with the
    /// heads, listed by the same resolve.
    pub parents: BTreeMap<String, Vec<String>>,
    /// A listen through or onto a union: what each member's traversal is
    /// watched under, in its plan's order of members (`heads` and `parents`
    /// are theirs together); none for any other listen. A head is of its
    /// member's type, and is watched by that member's edge.
    pub members: Vec<Watching>,
}

/// What one traversal of a listen is watched under: its heads, and the
/// records its hops reported per record hang off (`Resolution::parents`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Watching {
    pub heads: Vec<String>,
    pub parents: BTreeMap<String, Vec<String>>,
}

impl Watching {
    fn to_js(&self) -> Js {
        let mut members = obj! { "heads" => Js::strings(self.heads.clone()) };
        if !self.parents.is_empty() {
            members.insert("parents".into(), parents_js(&self.parents));
        }
        Js::Obj(members)
    }

    fn from_js(value: &Js) -> Option<Watching> {
        Some(Watching { heads: ids(value.get("heads")?)?, parents: parents_of(value)? })
    }
}

fn parents_js(parents: &BTreeMap<String, Vec<String>>) -> Js {
    Js::Obj(parents.iter().map(|(edge, ids)| (edge.clone(), Js::strings(ids.clone()))).collect())
}

fn ids(list: &Js) -> Option<Vec<String>> {
    list.as_array()?.iter().map(|h| h.as_str().map(str::to_string)).collect()
}

/// A value's `parents`. A store that predates them keeps none: nothing
/// reported per record.
fn parents_of(value: &Js) -> Option<BTreeMap<String, Vec<String>>> {
    match value.get("parents") {
        None | Some(Js::Null) => Some(BTreeMap::new()),
        Some(Js::Obj(parents)) => parents.iter().map(|(edge, list)| Some((edge.clone(), ids(list)?))).collect(),
        Some(_) => None,
    }
}

/// What the store keeps of a listen with a hop the host resolves
/// (`listens.states`): what its resolves came to, which resolving writes,
/// why it is paused (None: it is not) and how many arrivals it held and did
/// not run while paused, which only a pause, a held arrival or a resume
/// writes. A resume clears the count.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ListenState {
    pub resolution: Resolution,
    pub paused: Option<String>,
    pub held: u64,
}

fn opt(value: &Option<String>) -> Js {
    value.as_deref().map(Js::str).unwrap_or(Js::Null)
}

impl Resolution {
    /// As the store wire carries it (`listens.saveResolution`).
    pub fn to_js(&self) -> Js {
        Js::Obj(self.members())
    }

    fn members(&self) -> Obj {
        let mut members = obj! {
            "heads" => Js::strings(self.heads.clone()),
            "resolvedAt" => opt(&self.resolved_at),
            "failure" => opt(&self.failure),
        };
        if !self.parents.is_empty() {
            members.insert("parents".into(), parents_js(&self.parents));
        }
        if !self.members.is_empty() {
            members.insert("members".into(), Js::Arr(self.members.iter().map(Watching::to_js).collect()));
        }
        members
    }

    /// None: the value is not a resolution.
    pub fn from_js(value: &Js) -> Option<Resolution> {
        let heads = ids(value.get("heads")?)?;
        let members = match value.get("members") {
            None | Some(Js::Null) => Vec::new(),
            Some(list) => list.as_array()?.iter().map(Watching::from_js).collect::<Option<_>>()?,
        };
        Some(Resolution { heads, resolved_at: text(value, "resolvedAt")?, failure: text(value, "failure")?, parents: parents_of(value)?, members })
    }

    /// What the traversal of member `member` of the listen `plan` describes
    /// is watched under: the listen's own heads and parents for a listen
    /// over no union.
    pub fn watching(&self, plan: &ListenPlan, member: usize) -> Watching {
        match plan.members.is_empty() {
            true => Watching { heads: self.heads.clone(), parents: self.parents.clone() },
            false => self.members.get(member).cloned().unwrap_or_default(),
        }
    }
}

impl ListenState {
    /// As the store wire carries it (`listens.states`).
    pub fn to_js(&self) -> Js {
        let mut members = self.resolution.members();
        members.insert("paused".into(), opt(&self.paused));
        members.insert("held".into(), Js::Num(self.held.into()));
        Js::Obj(members)
    }

    /// None: the value is not a listen's state.
    pub fn from_js(value: &Js) -> Option<ListenState> {
        // A store that predates the count answers none: no arrival held.
        let held = match value.get("held") {
            None | Some(Js::Null) => 0,
            Some(Js::Num(n)) => n.as_u64()?,
            Some(_) => return None,
        };
        Some(ListenState { resolution: Resolution::from_js(value)?, paused: text(value, "paused")?, held })
    }
}

/// A member that is a string or null; None: it is neither.
fn text(value: &Js, key: &str) -> Option<Option<String>> {
    match value.get(key) {
        None | Some(Js::Null) => Some(None),
        Some(Js::Str(s)) => Some(Some(s.clone())),
        Some(_) => None,
    }
}

/// The name the type keyed `key` in the listen's plan shows an author: its
/// connection's own answer, the key itself where the schema is not at hand.
pub fn shown_type(listen: &Listen, key: &str) -> String {
    listen.schema.as_ref().map_or(key, |schema| shown_name(schema, key)).to_string()
}

/// The record type a listen's last edge hangs off: what its heads are. A
/// listen over a union whose members' heads are of several types names
/// them all (`Person or Company record`).
pub fn position_of(listen: &Listen) -> String {
    let types: Vec<String> = head_types(listen).iter().map(|key| shown_type(listen, key)).collect();
    match types.as_slice() {
        [one] => one.clone(),
        several => format!("{} record", several.join(" or ")),
    }
}

/// The record types a listen's heads are, each once: one per member whose
/// traversal the host resolves.
fn head_types(listen: &Listen) -> Vec<String> {
    let mut types: Vec<String> = Vec::new();
    for plan in listen.plan.member_plans().iter().filter(|plan| crate::edge_polls::resolves_plan(plan)) {
        let hops = plan.hops.as_slice();
        if let Some(to) = hops.len().checked_sub(2).map(|i| &hops[i].to)
            && !types.contains(to)
        {
            types.push(to.clone());
        }
    }
    types
}

/// How many records the listen is watched under, as `listen-fire listens`
/// says it: `3 Boards`, or for a listen over a union whose members' heads
/// are of several types, each type's (`1 Person and 1 Company`).
pub fn watched_count(listen: &Listen, resolution: &Resolution) -> String {
    let types = head_types(listen);
    if types.len() < 2 {
        return counted(resolution.heads.len(), &position_of(listen));
    }
    let mut by_type: Vec<(String, usize)> = types.into_iter().map(|t| (t, 0)).collect();
    for (member, plan) in listen.plan.member_plans().iter().enumerate() {
        let hops = plan.hops.as_slice();
        let Some(to) = hops.len().checked_sub(2).map(|i| &hops[i].to) else { continue };
        if let Some((_, n)) = by_type.iter_mut().find(|(t, _)| t == to) {
            *n += resolution.watching(&listen.plan, member).heads.len();
        }
    }
    by_type.iter().map(|(t, n)| counted(*n, &shown_type(listen, t))).collect::<Vec<_>>().join(" and ")
}

/// What a listen's earlier hops land on: its heads, and the records each
/// resolved hop reported per record hangs off; for a listen over a union,
/// each member's too, theirs together at the top.
pub struct Listed {
    pub heads: Vec<Head>,
    /// By the hop's edge (`Resolution.parents`).
    pub parents: BTreeMap<String, Vec<String>>,
    /// `Resolution.members`.
    pub members: Vec<Watching>,
}

impl Listed {
    /// As the store keeps it, listed now.
    pub fn resolution(self) -> Resolution {
        Resolution { heads: self.heads.into_iter().map(|h| h.record_id).collect(), resolved_at: Some(iso(0)), failure: None, parents: self.parents, members: self.members }
    }
}

/// The listen's heads, and the records each resolved hop whose module
/// reports its changes per record it hangs off (`reported_per_record`)
/// hangs off: each traversal the host resolves of it (its own, or each
/// member's of a union) walked once. More than lf.yaml's `listenScopeLimit`
/// heads of the listen, all its members' together, is a failure, as is more
/// than it on one walk.
pub async fn resolve_walk(session: &Session, set: &FileSet, listen: &Listen, origin: CallOrigin<'_>) -> Result<Listed, ResolveFailure> {
    if listen.plan.members.is_empty() {
        let (heads, parents) = walk_traversal(session, set, listen, &listen.plan, origin).await?;
        return Ok(Listed { heads, parents, members: Vec::new() });
    }
    let (mut heads, mut parents, mut members) = (Vec::<Head>::new(), BTreeMap::<String, Vec<String>>::new(), Vec::new());
    for plan in listen.plan.member_plans() {
        if !crate::edge_polls::resolves_plan(&plan) {
            members.push(Watching::default());
            continue;
        }
        let (own, own_parents) = walk_traversal(session, set, listen, &plan, origin).await?;
        for head in &own {
            if !heads.iter().any(|h| h.record_id == head.record_id) {
                heads.push(head.clone());
            }
        }
        for (edge, ids) in &own_parents {
            let kept = parents.entry(edge.clone()).or_default();
            kept.extend(ids.iter().filter(|id| !kept.contains(id)).cloned().collect::<Vec<_>>());
        }
        members.push(Watching { heads: own.into_iter().map(|h| h.record_id).collect(), parents: own_parents });
    }
    let limit = session.project.listen_scope_limit;
    if heads.len() > limit {
        return Err(ResolveFailure::OverLimit { limit, position: position_of(listen) });
    }
    Ok(Listed { heads, parents, members })
}

/// The heads of one traversal of the listen (its own, or one member's), and
/// the records each of its resolved hops reported per record hangs off: its
/// earlier hops walked once through the engine off its connection, in its
/// own file, as a walk in a run reads them (each hop's WHERE, the part its
/// module takes and the part the engine checks alike), with no run row. A
/// hop's records are read from that walk: what the hop before it landed on,
/// whether or not a later hop went on from them. More than lf.yaml's
/// `listenScopeLimit` of either is a failure, never a cut, named by the type
/// that overflowed: the walk stops one past it at its last hop, so a listen
/// over its limit is never listed whole.
async fn walk_traversal(session: &Session, set: &FileSet, listen: &Listen, plan: &ListenPlan, origin: CallOrigin<'_>) -> Result<(Vec<Head>, BTreeMap<String, Vec<String>>), ResolveFailure> {
    let earlier = &plan.hops[..plan.hops.len().saturating_sub(1)];
    let limit = session.project.listen_scope_limit;
    let walk = Walk { source: &set.file(&listen.file).source, connection: &plan.connection, hops: earlier, limit: Some(limit), origin };
    let walked = session.read_positions(set, walk).await.map_err(ResolveFailure::Read)?;
    // What each earlier hop landed on: `along`, then the heads' own hop.
    let landed_by = |hop: usize| if hop + 1 == earlier.len() { Some(&walked.landed) } else { walked.along.get(hop) };
    let mut parents = BTreeMap::new();
    let mut watched_under = |edge: &str, hop: usize| -> Result<(), ResolveFailure> {
        let level = landed_by(hop).ok_or_else(|| ResolveFailure::Read(format!("the walk said nothing of what {} landed on", plan.hops[hop].edge)))?;
        let ids = distinct_heads(level)?.into_iter().map(|head| head.record_id).collect::<Vec<_>>();
        if ids.len() > limit {
            return Err(ResolveFailure::OverLimit { limit, position: shown_type(listen, &plan.hops[hop].to) });
        }
        parents.insert(edge.to_string(), ids);
        Ok(())
    };
    for index in reported_per_record(set, listen, plan) {
        watched_under(&plan.hops[index].edge, index - 1)?;
    }
    if let Some(last) = plan.hops.last()
        && let Some(scoped_by) = crate::edge_polls::declared(set, listen, plan).and_then(|declared| declared.scoped_by)
    {
        let hop = earlier.iter().rposition(|hop| hop.edge == scoped_by).ok_or_else(|| {
            ResolveFailure::Read(format!("its module subscribes to '{}' once per record its '{scoped_by}' hop lands on, and no earlier hop of the listen walks '{scoped_by}'", last.edge))
        })?;
        watched_under(&last.edge, hop)?;
    }
    let heads = distinct_heads(&walked.landed)?;
    if heads.len() > limit {
        let position = earlier.last().map(|hop| shown_type(listen, &hop.to)).unwrap_or_default();
        return Err(ResolveFailure::OverLimit { limit, position });
    }
    Ok((heads, parents))
}

/// The records `positions` are, each once, in the order first landed on.
fn distinct_heads(positions: &[Js]) -> Result<Vec<Head>, ResolveFailure> {
    let mut seen = BTreeSet::new();
    let mut heads = Vec::new();
    for position in positions {
        let head = head_of(position).ok_or_else(|| ResolveFailure::Read(format!("a record it landed on names no id: {}", position.to_json())))?;
        if seen.insert(head.record_id.clone()) {
            heads.push(head);
        }
    }
    Ok(heads)
}

/// The indexes of the listen's resolved hops whose module reports their
/// changes per record they hang off (`membersChange: "pushed"` with
/// `delivery: scope`): each is watched once per such record.
pub fn reported_per_record(set: &FileSet, listen: &Listen, plan: &ListenPlan) -> Vec<usize> {
    plan.hops
        .iter()
        .enumerate()
        .filter(|(index, hop)| *index > 0 && hop.judged == HopJudged::Resolved)
        .filter(|(_, hop)| {
            crate::edge_polls::hop_schema(set, listen, hop).is_some_and(|declared| {
                pushed(&declared) && declared.get("delivery").and_then(Js::as_str) == Some("scope")
            })
        })
        .map(|(index, _)| index)
        .collect()
}

fn head_of(position: &Js) -> Option<Head> {
    let identity = position.get("identity")?;
    let record_id = match identity.get("recordId")? {
        Js::Str(id) => id.clone(),
        Js::Num(n) => n.to_string(),
        _ => return None,
    };
    let record_type = position.get("recordType").and_then(Js::as_str).unwrap_or_default().to_string();
    Some(Head { record_id, record_type, data: identity.get("data").cloned().unwrap_or(Js::Null) })
}

/// How a set's listens are read as it opens.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Opening {
    /// A session that only runs or inspects: each is watched on the heads
    /// the store kept, and nothing is listed.
    Kept,
    /// The session that routes listens opens: each is watched on the heads
    /// the store kept, and those it kept none for, or a failure for, are
    /// resolved now (an edited listen is another listen, its pipeline named
    /// by its plan and its connection, so it was never resolved); every
    /// failure is said, and a failure that cleared.
    Routing,
    /// A routing session's set was reloaded: as `Routing`, saying only the
    /// failures that changed.
    Reloaded,
}

/// The listens of the set with a hop the host resolves, read as the set
/// opens (`opening`): each watched on the heads the store kept for it, or
/// resolved now. The lines to print: failures, and each listen resolved
/// only as listen-fire opens, said once.
pub async fn open(session: &Session, set: &FileSet, opening: Opening) -> Result<Vec<String>, String> {
    let kept = watch_kept(session, set)?.states;
    let mut lines = Vec::new();
    if opening == Opening::Kept {
        return Ok(lines);
    }
    for listen in set.listens.iter().filter(|l| crate::edge_polls::resolves(l)) {
        let pipeline = listen.pipeline();
        if let Some(line) = at_open_only(session, set, listen)
            && session.says_once(&line)
        {
            lines.push(line);
        }
        let stale = kept.get(&pipeline).is_none_or(|state| state.resolution.resolved_at.is_none() || state.resolution.failure.is_some());
        if !stale {
            continue;
        }
        let changed = match resolve(session, set, listen, CallOrigin::Command(session.state_of())).await? {
            Resolved::Kept(line) => line,
            Resolved::Elsewhere => {
                arm_again(session, listen)?;
                None
            }
        };
        match opening {
            Opening::Routing => {
                let failure = session.store.listen_state(&pipeline).map_err(|e| e.to_string())?.and_then(|state| state.resolution.failure);
                lines.extend(failure.or(changed));
            }
            Opening::Reloaded => lines.extend(changed),
            Opening::Kept => {}
        }
    }
    Ok(lines)
}

/// What the store keeps of a set's listens, as `watch_kept` read it.
pub struct Kept {
    pub states: BTreeMap<String, ListenState>,
    /// Some listen's heads were not those this process watched.
    pub moved: bool,
}

/// Watch each listen of the set with a hop the host resolves on the heads
/// the store keeps for it: every process routing it watches those, whichever
/// resolved it (one that kept none watches none). One read of the store.
pub fn watch_kept(session: &Session, set: &FileSet) -> Result<Kept, String> {
    let resolving: Vec<&Listen> = set.listens.iter().filter(|l| crate::edge_polls::resolves(l)).collect();
    if resolving.is_empty() {
        return Ok(Kept { states: BTreeMap::new(), moved: false });
    }
    let pipelines: Vec<String> = resolving.iter().map(|l| l.pipeline()).collect();
    let states = session.store.listen_states(&pipelines).map_err(|e| e.to_string())?;
    let mut moved = false;
    for (listen, pipeline) in resolving.into_iter().zip(&pipelines) {
        let resolution = states.get(pipeline).map(|state| state.resolution.clone()).unwrap_or_default();
        moved |= set.watch(listen, &resolution);
    }
    Ok(Kept { states, moved })
}

/// The line said of a listen resolved only as listen-fire opens: none of
/// its resolved hops declares a cadence (`membersChange: { relistEverySeconds }`) or reports
/// its changes (`membersChange: "pushed"`), and lf.yaml names no
/// `resolveEvery` for its connection. None for any other.
pub fn at_open_only(session: &Session, set: &FileSet, listen: &Listen) -> Option<String> {
    if !resolved_at_open_only(session, set, listen) {
        return None;
    }
    let connection = listen.credential.as_deref().unwrap_or(&listen.adapter);
    Some(format!(
        "{}:{} is resolved at open only: no hop it resolves declares membersChange, so the {}s it watches are listed again only when listen-fire opens; lf.yaml's `resolveEvery: {{ {connection}: <duration> }}` lists them on a clock",
        listen.file,
        listen.movement_name,
        position_of(listen)
    ))
}

/// Whether the listen is resolved only as listen-fire opens (`at_open_only`).
pub fn resolved_at_open_only(session: &Session, set: &FileSet, listen: &Listen) -> bool {
    crate::edge_polls::resolves(listen) && every_ms(set, listen, &session.project.resolve_every).is_none() && pushed_parents(set, listen).is_empty()
}

/// How long one resolve holds a listen, so two processes never list it at
/// once: past it, a resolve that has not kept what it listed is taken
/// over, and keeps nothing. A run's lease: the same silence is a dead process.
const RESOLVE_HOLD_MS: i64 = crate::run_host::RUN_LEASE_TTL_MS;

/// What resolving a listen came to.
pub enum Resolved {
    /// It was listed and kept: the line to print when its failure changed
    /// (one that cleared included).
    Kept(Option<String>),
    /// Another process holds it, listing it now: it is watched on what that
    /// one keeps (`watch_kept`). That listing may have begun before what
    /// asked for this one changed, or its process may be gone, so the
    /// listen is listed again once the hold is let go (`arm_again`).
    Elsewhere,
}

/// The listen's `resolve_listen` row, due now: a resolve another process
/// held is tried again by whichever worker claims it, until the hold is let
/// go or lapses (`Next::Busy` on each try it meets the hold). It is the
/// listen's one row, so a listen also resolved on a clock has its next
/// resolve brought forward, never a second row.
pub fn arm_again(session: &Session, listen: &Listen) -> Result<(), String> {
    session.store.enqueue(RESOLVE_WORK_KIND, &row_key(listen), &row_payload(listen), None, None).map_err(|e| e.to_string())?;
    crate::wake::queued(RESOLVE_WORK_KIND, None);
    Ok(())
}

/// Resolve the listen again, keep what it came to, and watch its last edge
/// under its heads from now: a head that dropped out loses its cursor. Over
/// its limit it is suspended, watched nowhere; a failed read keeps the heads
/// it had, and when they were listed. Its pause is the pause's own. Its
/// walk's calls are made from `origin`, which the caller names.
pub async fn resolve(session: &Session, set: &FileSet, listen: &Listen, origin: CallOrigin<'_>) -> Result<Resolved, String> {
    let pipeline = listen.pipeline();
    let Some(token) = session.store.claim_listen_resolve(&pipeline, RESOLVE_HOLD_MS).map_err(|e| e.to_string())? else {
        return Ok(Resolved::Elsewhere);
    };
    let before = session.store.listen_state(&pipeline).map_err(|e| e.to_string())?.unwrap_or_default().resolution;
    let polled = crate::edge_polls::polled_keys(set);
    let resolution = match resolve_walk(session, set, listen, origin).await {
        Ok(listed) => listed.resolution(),
        Err(failure @ ResolveFailure::OverLimit { .. }) => Resolution { resolved_at: Some(iso(0)), failure: Some(failure.line(listen)), ..Resolution::default() },
        Err(failure @ ResolveFailure::Read(_)) => Resolution { failure: Some(failure.line(listen)), ..before.clone() },
    };
    if !session.store.save_listen_resolution(&pipeline, &token, &resolution).map_err(|e| e.to_string())? {
        return Ok(Resolved::Elsewhere);
    }
    set.watch(listen, &resolution);
    let still = crate::edge_polls::polled_keys(set);
    for key in polled.keys().filter(|key| key.scope.is_some() && !still.contains_key(*key)) {
        session.store.save_inbound_checkpoint(&crate::edge_polls::poll_subscription(key), &Js::Null).map_err(|e| e.to_string())?;
    }
    Ok(Resolved::Kept(match (&before.failure, &resolution.failure) {
        (before, now) if before == now => None,
        (_, Some(failure)) => Some(failure.clone()),
        (Some(_), None) => Some(format!("{}:{} watches {} again", listen.file, listen.movement_name, watched_count(listen, &resolution))),
        (None, None) => None,
    }))
}

/// `n` of `position`, said as a person counts them.
pub fn counted(n: usize, position: &str) -> String {
    match n {
        1 => format!("1 {position}"),
        n => format!("{n} {position}s"),
    }
}

/// How often the listen is resolved again on a clock, in milliseconds: the
/// operator's `resolveEvery` for its connection (the credential it names,
/// else its module), else the shortest `membersChange`'s `relistEverySeconds` its resolved
/// hops declare. None: no hop declares one (its module reports its parents'
/// changes, `membersChange: "pushed"`), and the operator names none.
pub fn every_ms(set: &FileSet, listen: &Listen, resolve_every: &std::collections::BTreeMap<String, i64>) -> Option<i64> {
    if !crate::edge_polls::resolves(listen) {
        return None;
    }
    if let Some(ms) = resolve_every.get(listen.credential.as_deref().unwrap_or(&listen.adapter)) {
        return Some(*ms);
    }
    listen
        .plan
        .member_plans()
        .iter()
        .flat_map(|plan| resolved_hops(set, listen, plan).into_iter().map(|(_, declared)| declared).collect::<Vec<_>>())
        .filter_map(|declared| match declared.get("membersChange").and_then(|change| change.get("relistEverySeconds")) {
            Some(Js::Num(seconds)) => seconds.as_u64(),
            _ => None,
        })
        .min().map(crate::edge_polls::seconds_ms)
}

/// The edges of the listen's resolved hops whose module reports their
/// members' changes (`membersChange: "pushed"`): an arrival on one resolves
/// the listen again. Each once, whichever members of a union walk it.
pub fn pushed_parents(set: &FileSet, listen: &Listen) -> Vec<String> {
    let mut edges: Vec<String> = Vec::new();
    for plan in listen.plan.member_plans() {
        for hop in pushed_parent_hops(set, listen, &plan) {
            if !edges.contains(&hop.edge) {
                edges.push(hop.edge);
            }
        }
    }
    edges
}

/// The resolved hops of one traversal of the listen (its own, or one
/// member's) whose module reports their changes.
pub fn pushed_parent_hops(set: &FileSet, listen: &Listen, plan: &ListenPlan) -> Vec<PlanHop> {
    resolved_hops(set, listen, plan).into_iter().filter(|(_, declared)| pushed(declared)).map(|(hop, _)| hop.clone()).collect()
}

/// Whether a hop's module reports its members' changes (`membersChange:
/// "pushed"`).
fn pushed(declared: &Js) -> bool {
    declared.get("membersChange").and_then(Js::as_str) == Some("pushed")
}

/// The resolved hops of one traversal of the listen, each with what its
/// module declares of it.
fn resolved_hops<'p>(set: &FileSet, listen: &Listen, plan: &'p ListenPlan) -> Vec<(&'p PlanHop, Js)> {
    plan.hops.iter().filter(|hop| hop.judged == HopJudged::Resolved).filter_map(|hop| Some((hop, crate::edge_polls::hop_schema(set, listen, hop)?))).collect()
}

/// The key of the work row that resolves the listen again: one per listen.
pub fn row_key(listen: &Listen) -> String {
    format!("{RESOLVE_WORK_KIND}:{}", listen.pipeline())
}

/// The work row that resolves the listen again, as it is armed.
pub fn row_payload(listen: &Listen) -> Js {
    Js::Obj(Obj::from_iter([("pipeline".to_string(), Js::Str(listen.pipeline()))]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listens_state_crosses_the_store_wire_as_it_is() {
        let resolution = Resolution { heads: vec!["b1".into(), "b2".into()], resolved_at: Some("2026-10-31T09:00:00.000Z".into()), failure: Some("LISTEN_SCOPE_LIMIT: …".into()), parents: BTreeMap::new(), members: Vec::new() };
        assert_eq!(resolution.to_js().to_json(), r#"{"heads":["b1","b2"],"resolvedAt":"2026-10-31T09:00:00.000Z","failure":"LISTEN_SCOPE_LIMIT: …"}"#);
        assert_eq!(Resolution::from_js(&resolution.to_js()), Some(resolution.clone()));
        let state = ListenState { resolution, paused: Some("LISTEN_LOOP: …".into()), held: 3 };
        assert_eq!(state.to_js().to_json(), r#"{"heads":["b1","b2"],"resolvedAt":"2026-10-31T09:00:00.000Z","failure":"LISTEN_SCOPE_LIMIT: …","paused":"LISTEN_LOOP: …","held":3}"#);
        assert_eq!(ListenState::from_js(&state.to_js()), Some(state));
        let never = ListenState::default();
        assert_eq!(never.to_js().to_json(), r#"{"heads":[],"resolvedAt":null,"failure":null,"paused":null,"held":0}"#, "never resolved");
        assert_eq!(ListenState::from_js(&never.to_js()), Some(never.clone()));
        assert_eq!(ListenState::from_js(&Js::parse(br#"{"heads":[],"resolvedAt":null,"failure":null,"paused":null}"#).unwrap()), Some(never), "a store that keeps no count holds none");
        assert_eq!(ListenState::from_js(&Js::parse(br#"{"heads":[],"held":-1}"#).unwrap()), None, "a count is a whole number");
        assert_eq!(ListenState::from_js(&Js::parse(br#"{"heads":[1],"resolvedAt":"x"}"#).unwrap()), None, "a head is an id");
        assert_eq!(ListenState::from_js(&Js::parse(br#"{"resolvedAt":"x"}"#).unwrap()), None, "its heads are said, if none");
        let per_base = Resolution { heads: vec!["tblA".into()], parents: BTreeMap::from([("Tables".to_string(), vec!["appA".to_string()])]), ..Resolution::default() };
        assert_eq!(per_base.to_js().to_json(), r#"{"heads":["tblA"],"resolvedAt":null,"failure":null,"parents":{"Tables":["appA"]}}"#, "the records a hop reported per record hangs off are kept beside the heads");
        assert_eq!(Resolution::from_js(&per_base.to_js()), Some(per_base));
        assert_eq!(Resolution::from_js(&Js::parse(br#"{"heads":[],"parents":{"Tables":[1]}}"#).unwrap()), None, "a parent is an id");
        let union = Resolution {
            heads: vec!["p1".into(), "c1".into()],
            members: vec![Watching { heads: vec!["p1".into()], parents: BTreeMap::new() }, Watching { heads: vec!["c1".into()], parents: BTreeMap::from([("Spaces".to_string(), vec!["s1".to_string()])]) }],
            ..Resolution::default()
        };
        assert_eq!(
            union.to_js().to_json(),
            r#"{"heads":["p1","c1"],"resolvedAt":null,"failure":null,"members":[{"heads":["p1"]},{"heads":["c1"],"parents":{"Spaces":["s1"]}}]}"#,
            "a listen over a union keeps each member's heads beside them all, in one state"
        );
        assert_eq!(Resolution::from_js(&union.to_js()), Some(union));
        assert_eq!(Resolution::from_js(&Js::parse(br#"{"heads":[],"members":[{"heads":[1]}]}"#).unwrap()), None, "a member's head is an id");
    }

    #[test]
    fn a_head_is_named_by_the_id_its_position_carries() {
        let position = Js::parse(br#"{"adapterType":"feed","recordType":"Board","identity":{"kind":"stable","recordId":"b1","data":{"Name":"Ops"}}}"#).unwrap();
        let head = head_of(&position).unwrap();
        assert_eq!((head.record_id.as_str(), head.record_type.as_str(), head.data.to_json()), ("b1", "Board", r#"{"Name":"Ops"}"#.to_string()));
        let numbered = Js::parse(br#"{"recordType":"Board","identity":{"kind":"stable","recordId":7}}"#).unwrap();
        assert_eq!(head_of(&numbered).unwrap().record_id, "7");
        assert_eq!(head_of(&Js::parse(br#"{"recordType":"Board","identity":{"kind":"unstable","data":{}}}"#).unwrap()), None);
    }

    /// The types a listen's heads are come from its plan, which keys each by
    /// its module's own id: an author is told the name the type shows.
    #[test]
    fn a_type_is_said_by_the_name_it_shows_not_the_key_its_module_files_it_under() {
        let plan = r#"{"movement":"a","connection":"f","adapter":"feed","hops":[{"edge":"Boards","from":"","to":"tblBoard","judged":"resolved"},{"edge":"Notes","from":"tblBoard","to":"tblNote","judged":"arrival"}]}"#;
        let schema = r#"{"positions":{"tblBoard":{"displayName":"Board","properties":{},"edges":{}},"tblNote":{"displayName":"Note","properties":{},"edges":{}}},"collections":{},"writableRoots":{}}"#;
        let listen = Listen {
            file: "notes".into(),
            adapter: "feed".into(),
            movement_name: "a".into(),
            credential: None,
            payload: None,
            args: Vec::new(),
            plan: serde_json::from_str(plan).unwrap(),
            trigger_awaits: Default::default(),
            field_ids: Default::default(),
            schema: Some(movement_parser::catalog::types::read_catalog(schema).unwrap()),
        };
        assert_eq!(position_of(&listen), "Board");
        assert_eq!(shown_type(&listen, "tblNote"), "Note");
        assert_eq!(
            ResolveFailure::OverLimit { limit: 2, position: shown_type(&listen, "tblBoard") }.line(&listen),
            "LISTEN_SCOPE_LIMIT: notes:a matched more Boards than its limit of 2; it is suspended until its filter matches fewer"
        );
        assert_eq!(ResolveFailure::Read("feed: down".into()).line(&listen), "LISTEN_RESOLVE_FAILED: notes:a could not list the Boards it watches: feed: down");
        assert_eq!(watched_count(&listen, &Resolution { heads: vec!["b1".into(), "b2".into()], ..Resolution::default() }), "2 Boards");
    }

    #[test]
    fn a_failure_is_said_by_name() {
        let plan = r#"{"movement":"a","connection":"f","adapter":"feed","hops":[{"edge":"Boards","from":"","to":"Board","judged":"resolved"},{"edge":"Notes","from":"Board","to":"Note","judged":"arrival"}]}"#;
        let listen = Listen {
            file: "notes".into(),
            adapter: "feed".into(),
            movement_name: "a".into(),
            credential: None,
            payload: None,
            args: Vec::new(),
            plan: serde_json::from_str(plan).unwrap(),
            trigger_awaits: Default::default(),
            field_ids: Default::default(),
            schema: None,
        };
        assert_eq!(position_of(&listen), "Board");
        assert_eq!(
            ResolveFailure::OverLimit { limit: 2, position: position_of(&listen) }.line(&listen),
            "LISTEN_SCOPE_LIMIT: notes:a matched more Boards than its limit of 2; it is suspended until its filter matches fewer"
        );
        assert_eq!(
            ResolveFailure::OverLimit { limit: 1, position: "Base".into() }.line(&listen),
            "LISTEN_SCOPE_LIMIT: notes:a matched more Bases than its limit of 1; it is suspended until its filter matches fewer",
            "the records a hop reported per record hangs off overflowed: said by their type"
        );
        assert_eq!(ResolveFailure::Read("feed: down".into()).line(&listen), "LISTEN_RESOLVE_FAILED: notes:a could not list the Boards it watches: feed: down");
        assert_eq!((counted(1, "Board"), counted(2, "Board"), counted(0, "Board")), ("1 Board".to_string(), "2 Boards".to_string(), "0 Boards".to_string()));
    }

    /// A union's members, as the module describes them, whose ids sort the
    /// other way from the names they show: `grpTeam` shows `Team`,
    /// `tblPerson` shows `Person`. 0.18.1 kept each member's heads by the
    /// member's place, the members placed by the names they show: after an
    /// upgrade each member reads the heads 0.18.1 kept for it. The state is
    /// the 0.18.1 tool's own, its `listen_state` row for
    /// `a_listen_over_a_union_whose_records_are_stamped_with_the_names_they_show_watches_each_members_heads`,
    /// printed by `LF_BIN=<the 0.18.1 tool> cargo test --test listen_names`.
    #[test]
    fn the_heads_0_18_1_kept_for_a_member_of_a_union_are_read_by_that_member() {
        let js = |text: &str| Js::parse(text.as_bytes()).unwrap();
        let entries = [
            js(r#"{ "typeId": "tblCo", "displayName": "Company", "collectionName": "Companies", "readable": true, "membersChange": { "relistEverySeconds": 3600 } }"#),
            js(r#"{ "typeId": "tblPerson", "displayName": "Person", "collectionName": "People", "readable": true }"#),
            js(r#"{ "typeId": "grpTeam", "displayName": "Team", "collectionName": "Teams", "readable": true }"#),
            js(r#"{ "typeId": "tblLead", "displayName": "Lead", "collectionName": "Leads", "readable": true }"#),
            js(r#"{ "typeId": "tblPitch", "displayName": "Pitch", "collectionName": "Pitches", "readable": true }"#),
        ];
        let deals = |target: &str| format!(r#"{{ "fieldId": "Deals", "name": "Deals", "targetTypeId": "{target}", "listenable": true, "delivery": "polled", "pollEverySeconds": 60, "identity": "id" }}"#);
        let described = |type_id: &str, shown: &str, references: &str| {
            js(&format!(r#"{{ "typeId": "{type_id}", "displayName": "{shown}", "fields": [{{ "fieldId": "Name", "displayName": "Name", "kind": "string" }}], "references": [{references}] }}"#))
        };
        let owners = r#"{ "fieldId": "Owners", "name": "Owners", "targetTypeIds": ["grpTeam", "tblPerson"], "membersChange": { "relistEverySeconds": 3600 } }"#;
        let descriptors: indexmap::IndexMap<String, Js> = [
            ("tblCo".to_string(), described("tblCo", "Company", owners)),
            ("tblPerson".to_string(), described("tblPerson", "Person", &deals("tblLead"))),
            ("grpTeam".to_string(), described("grpTeam", "Team", &deals("tblPitch"))),
            ("tblLead".to_string(), described("tblLead", "Lead", "")),
            ("tblPitch".to_string(), described("tblPitch", "Pitch", "")),
        ]
        .into_iter()
        .collect();
        let schema = crate::schema::describe_external_schema("crm", &crate::schema::Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        let catalog = js(&format!(r#"{{"adapters":{{"crm":{{"canFire":true,"constructionArgs":[],"schemas":{{"":{}}}}}}},"credentials":{{}},"plugins":{{}}}}"#, schema.to_json()));
        let source = "import { crm } from adapters\n\nc = connect crm\n\nfunction f(x: <c-[:Leads]-> | c-[:Pitches]->>) {\n  return 1\n}\n\nlisten to c-[x:Companies]->-[o:Owners WHERE o.Name == \"Acme\"]->-[d:Deals]-> fire f\n";
        let files = vec![crate::sources::MovementFile { name: "m".into(), path: std::path::PathBuf::from("m.mvt"), source: source.into(), version: None }];
        let read = crate::routing::listens_across(&crate::sources::Parsed::each(&files, &[]), &catalog);
        assert_eq!(read.unwatched, Vec::<String>::new());
        let listen = &read.listens[0];
        let kept = ListenState::from_js(&js(r#"{"heads":["p1","g1"],"resolvedAt":"2026-12-25T08:13:40.866Z","failure":null,"members":[{"heads":["p1"]},{"heads":["g1"]}],"paused":null,"held":0}"#)).unwrap();
        let read_by: Vec<(String, Vec<String>)> = listen.plan.members.iter().enumerate().map(|(member, plan)| (shown_type(listen, &plan.hops[1].to), kept.resolution.watching(&listen.plan, member).heads)).collect();
        assert_eq!(read_by, [("Person".to_string(), vec!["p1".to_string()]), ("Team".to_string(), vec!["g1".to_string()])]);
    }
}
