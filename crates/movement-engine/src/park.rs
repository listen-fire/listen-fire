//! A flow parked and resumed: the `ParkedScopeState` of
//! docs/contracts/park-state.md, version 3. Every piece of run state is
//! written as the TypeScript engine's version 1 writes it; CODE is not: a
//! closure, a kept walk, a body-local node declaration and a run-time arm
//! are named by their place in the pinned program (crate::code), and the
//! text of every library the run linked rides beside them (`libraries`), so
//! a resume reads the code the run parked with whatever the team has saved
//! since.
//!
//! - **Park** (any await: `sleep`, `until`, an edge's arrival, a
//!   combinator; and a suspension): one state for the whole run, written in
//!   the order serialize.ts writes it (`ParkWriter` numbers nodes and walks
//!   across the scope chain, the frames and the journal together): the
//!   leaf's address, `bindingName` (`presenceBind`, `until`), the scope
//!   chain root first, then `frames` innermost last — a call's (its site,
//!   finished calls, the callee's scope), a collection op's member, a
//!   combinator arm's (its join, `keepArmCount`).
//! - **Suspension** (run.ts `suspendFlow`): the flow stops just before a
//!   statement, its state `suspended`, with a `journal` of the calls the
//!   statement had finished. A flow suspends when the run meets its cost cap
//!   (`suspendAtLimit`, which first marks the run paused, `commitLimitPause`),
//!   at each statement of a run already paused (`limitPaused`), and at a
//!   `suspendAt` address (before a statement, or before its k-th call). A
//!   host whose sink cannot suspend (it serves no `commitSuspension`, read
//!   off `SegmentInput::serves`) is asked nothing, and the run goes on (a
//!   pause), fails on its cap, or fails for want of a park (`suspendAt`), as
//!   the TypeScript does.
//! - **Resume** is `resume.rs` (`resumeAlongAddress`).
//!
//! `resume_refusal` refuses a state that does not read, another version, a
//! malformed `suspended`, and the binding kind no run makes (`blockMeta`),
//! before the run asks its host for anything.

use std::cell::RefCell;
use std::rc::Rc;

use serde::Deserialize;
use serde_json::Value as Json;

use crate::code::CodeAt;
use crate::bindings::{Binding, Declared, Handle, Held, InstanceBinding, LandingShape, Node, Scope};
use crate::env::Trail;
use crate::env::{json_round_trip, object_of};
use crate::host;
use crate::ledger::CapExceeded;
use crate::trace::TraceEntry;
use crate::js::{Js, JsObject};
use crate::flow::{Boundary, CallRecord};
use crate::run::{Address, Failure, Run, Stop};

/// The park state contract's version this engine writes
/// (docs/contracts/park-state.md): version 2 named code by its place in the
/// pinned program; version 3 parks a run's waits beside its records and an
/// await's captured values (0.13); version 4 holds no kept walk, `lazy`
/// being retired (0.14).
pub(crate) const PARK_STATE_VERSION: f64 = 4.0;

/// The version 0.13's engine wrote. It reads as version 4 unless it holds a
/// kept walk (`lazyWalk`, a node edge's `deferred`), which nothing here runs.
const PARK_STATE_VERSION_0_13: f64 = 3.0;

/// The version 0.12's engine wrote: its awaits parked on keys, which no
/// 0.13 host wakes.
const PARK_STATE_VERSION_0_12: f64 = 2.0;

/// The refusal of a state holding a kept walk.
const LAZY_WALK: &str = "resume_state_lazy_walk";

/// Why a state this engine does not resume, by name: one 0.12 parked, or
/// one holding a `lazy` walk.
pub fn version_refusal(state: &Json) -> Option<String> {
    let decoded = crate::env::decode(state).ok()?;
    match at(&decoded, "version") {
        Some(Js::Number(n)) if *n == PARK_STATE_VERSION_0_12 => {
            Some(format!("this run parked under listen-fire 0.12 (park state {PARK_STATE_VERSION_0_12}); this engine resumes park states {PARK_STATE_VERSION_0_13} and {PARK_STATE_VERSION}"))
        }
        Some(Js::Number(_)) if resume_refusal(state).as_deref() == Some(LAZY_WALK) => Some(format!(
            "this run paused holding a `lazy` walk (park state {PARK_STATE_VERSION_0_13}); `lazy` is retired in 0.14, and this engine resumes no run paused holding one"
        )),
        _ => None,
    }
}

/// What a resumed segment is handed (`ResumeMovementInput`'s state and mode).
#[derive(Debug, Clone, Deserialize)]
pub struct ResumeInput {
    /// On the eval wire (crate::env): its objects in their stored key order.
    pub state: Json,
    /// Re-enter AT the parked statement rather than step past it.
    #[serde(default)]
    pub reenter: bool,
    /// What to bind at the leaf on a step-past resume (an ask's answer), on
    /// the eval wire.
    #[serde(default)]
    pub answer: Option<Json>,
    /// A batch resume: a race arm that completes defers the race's
    /// settlement to the host (`deferRaceSettlement`).
    #[serde(default, rename = "deferRaceSettlement")]
    pub defer_race_settlement: bool,
}

/// What a park's state says between its `bindingName` and its scope chain.
pub(crate) enum Leaf<'a> {
    /// A `sleep`: `presenceBind` for `x = await sleep(…)`.
    Timer { presence: bool },
    /// An `await until(…)`'s timer: re-entered to test its condition again.
    Until,
    /// An await on a wait (crate::waits): the values its WHERE captured when
    /// it was first reached, which a re-entry judges arrivals with.
    Await { captured: &'a [Js] },
    /// An engine-initiated suspension, with the statement's finished calls.
    Suspended(&'a [(usize, CallRecord)]),
}

/// A park's state (run.ts `parkedState`), as the JavaScript object the
/// TypeScript writes — every key in its order (it crosses to the host on the
/// eval wire): `{version: 1, address, bindingName, …, scopeChain}`, then the
/// body boundaries the flow is inside (`frames`), when it is inside any. One
/// park's node table runs through the whole state, in the order it is
/// written.
pub(crate) async fn park_state(run: &Run<'_>, address: &str, binding_name: Option<&str>, leaf: Leaf<'_>, scope: &Rc<Scope>) -> Result<Js, Failure> {
    // The check takes in a walk's WHERE and ORDER BY no function that
    // waits; should one wait there all the same, the run fails here, before
    // anything is committed.
    if run.in_expression_call.get() > 0 {
        return Err(Failure::engine(
            "MOVENG_RUNTIME",
            format!("the run reached a wait at '{address}' inside a function a walk's WHERE or ORDER BY calls, where a wait has no place to come back to — the checker should have caught this"),
        ));
    }
    let state = one_park(|park| park_state_in(run, address, binding_name, &leaf, scope, park))?;
    run.store_library_sources(state).await
}

fn park_state_in(run: &Run<'_>, address: &str, binding_name: Option<&str>, leaf: &Leaf<'_>, scope: &Rc<Scope>, park: &mut ParkWriter) -> Result<Js, Failure> {
    let boundaries = run.boundaries.borrow().clone();
    // The frames' chains are written after the leaf's: a closure the leaf
    // reaches that holds one of their scopes names it, rather than writing it.
    for boundary in &boundaries {
        match boundary {
            Boundary::Call { site, .. } | Boundary::Member { site, .. } => park.carries_chain(&site.scope.chain_from_root()),
            Boundary::Arm { .. } => {}
        }
    }
    let mut state = vec![("version", Js::Number(PARK_STATE_VERSION)), ("address", Js::str(address)), ("bindingName", binding_name.map_or(Js::Null, Js::str))];
    match *leaf {
        Leaf::Timer { presence: true } => state.push(("presenceBind", Js::Bool(true))),
        Leaf::Timer { presence: false } | Leaf::Await { .. } => {}
        Leaf::Until => state.push(("until", Js::Bool(true))),
        Leaf::Suspended(journal) => {
            state.push(("suspended", Js::Bool(true)));
            state.push(("journal", serialize_journal(run, journal, park)?));
        }
    }
    state.push(("scopeChain", scope_chain(run, scope, park)?));
    if !boundaries.is_empty() {
        let frames = boundaries.iter().map(|boundary| serialize_boundary(run, boundary, park)).collect::<Result<Vec<_>, _>>()?;
        state.push(("frames", Js::array(frames)));
    }
    if let Leaf::Await { captured } = leaf {
        let captured = captured
            .iter()
            .map(|value| serialize_binding(run, "", &Binding::Value(crate::env::ValueBinding { value: value.clone(), trail: None, many: false }), park))
            .collect::<Result<Vec<_>, _>>()?;
        state.push(("captured", Js::array(captured)));
    }
    let event_waits = run.event_waits.borrow();
    if !event_waits.is_empty() {
        state.push(("eventWaits", Run::waits_js(&event_waits)));
    }
    let libraries = run.library_sources();
    if !libraries.is_empty() {
        let libraries = libraries.into_iter().map(|(path, source)| object_of(vec![("path", Js::str(path)), ("source", Js::str(source))])).collect();
        state.push(("libraries", Js::array(libraries)));
    }
    // The run's recorded values are budgeted across its segments.
    let spent = run.recorder.value_bytes();
    if spent > 0 {
        state.push(("recordedValueBytes", Js::Number(spent as f64)));
    }
    // A resume draws from the seed the run drew from, whatever seed its host
    // hands it. A run that has drawn nothing parks as it did before it could draw.
    if let Some(seed) = run.draws.seed().filter(|_| run.draws.drew()) {
        state.push(("randomSeed", Js::Number(seed as f64)));
    }
    // Every held name says where it was declared and its type: a resume
    // may check it by those types.
    if park.undeclared.is_empty() {
        state.push(("heldTypes", Js::Number(1.0)));
    }
    #[cfg(test)]
    UNDECLARED.with(|undeclared| *undeclared.borrow_mut() = park.undeclared.clone());
    Ok(object_of(state))
}

#[cfg(test)]
thread_local! {
    /// The names the last park on this thread held without a declaration:
    /// what a test names when a state says nothing of held types.
    pub(crate) static UNDECLARED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The declaration a held name was saved with (`declared`), its type kept
/// as saved; none when the park wrote none, or one that does not read.
pub(crate) fn declared_of(descriptor: &Js) -> Option<Declared> {
    let declared = at(descriptor, "declared")?;
    let file = match at(declared, "file") {
        None => crate::program::DeclaringFile::Root,
        Some(Js::String(path)) => crate::program::DeclaringFile::Library(path.to_string()),
        Some(_) => return None,
    };
    let place = items(at(declared, "at"));
    let number = |at: Option<&Js>| match at {
        Some(Js::Number(n)) if *n >= 0.0 && n.fract() == 0.0 => Some(*n as usize),
        _ => None,
    };
    let (Some(line), Some(col), 2) = (number(place.first()), number(place.get(1)), place.len()) else { return None };
    let written = at(declared, "type").map(crate::env::json_of_js);
    Some(Declared { file, at: (line, col), written: crate::bindings::WrittenType::Saved(written) })
}

/// A declaration whose value a parked state holds, keyed as the checker's
/// answer keys its `bindings`, with the type it was saved with (none: the
/// checker wrote none).
#[derive(Debug, Clone, PartialEq)]
pub struct HeldDeclaration {
    pub file: Option<String>,
    pub at: (u32, u32),
    pub name: String,
    pub written: Option<Json>,
}

/// Every declaration a parked state (on the eval wire, as a resume is
/// handed it) saved beside a value it holds: in each scope of its chain and
/// of its frames', and in what each held closure captured, wherever a
/// descriptor holds one. A name saved without its declaration is not among
/// them: one that needed none (under `heldTypes`), or one whose declaration
/// the park did not know (and then there is no `heldTypes`). Read by
/// the state's structure only: data the run held is never looked into.
pub fn held_declarations(state: &Json) -> Vec<HeldDeclaration> {
    let Ok(state) = crate::env::decode(state) else { return Vec::new() };
    let mut held = Vec::new();
    let chain = |scopes: Option<&Js>, held: &mut Vec<HeldDeclaration>| {
        for scope in items(scopes) {
            held_in_names(at(&scope, "bindings"), held);
            if let Some(parent) = at(&scope, "parent") {
                held_in_link(parent, held);
            }
        }
    };
    chain(at(&state, "scopeChain"), &mut held);
    for frame in items(at(&state, "frames")) {
        chain(at(&frame, "scopeChain"), &mut held);
        held_in_journal(at(&frame, "journal"), &mut held);
    }
    held_in_journal(at(&state, "journal"), &mut held);
    for value in items(at(&state, "captured")) {
        held_in_descriptor(&value, &mut held);
    }
    let mut seen = Vec::new();
    held.retain(|declaration| {
        let new = !seen.contains(declaration);
        if new {
            seen.push(declaration.clone());
        }
        new
    });
    held
}

/// A map of names to descriptors: each name's declaration, and what its
/// descriptor holds.
fn held_in_names(names: Option<&Js>, held: &mut Vec<HeldDeclaration>) {
    for (name, descriptor) in pairs(names) {
        if let Some(declared) = declared_of(descriptor) {
            let file = match declared.file {
                crate::program::DeclaringFile::Root => None,
                crate::program::DeclaringFile::Library(path) => Some(path),
            };
            let crate::bindings::WrittenType::Saved(written) = declared.written else { continue };
            held.push(HeldDeclaration { file, at: (declared.at.0 as u32, declared.at.1 as u32), name: name.clone(), written });
        }
        held_in_descriptor(descriptor, held);
    }
}

fn held_in_journal(journal: Option<&Js>, held: &mut Vec<HeldDeclaration>) {
    for event in items(journal) {
        if let Some(value) = at(&event, "value") {
            held_in_descriptor(value, held);
        }
    }
}

/// A scope a closure holds, written in place: its names, and the scopes it
/// is nested in.
fn held_in_link(link: &Js, held: &mut Vec<HeldDeclaration>) {
    if text(at(link, "kind")) == Some("scope") {
        held_in_names(at(link, "bindings"), held);
        if let Some(parent) = at(link, "parent") {
            held_in_link(parent, held);
        }
    }
}

/// The scopes one descriptor holds, through the descriptors it holds.
fn held_in_descriptor(descriptor: &Js, held: &mut Vec<HeldDeclaration>) {
    match text(at(descriptor, "kind")) {
        Some("closure") => {
            held_in_names(at(descriptor, "captured"), held);
            if let Some(link) = at(descriptor, "scope") {
                held_in_link(link, held);
            }
        }
        Some("tuple") => items(at(descriptor, "slots")).iter().for_each(|slot| held_in_descriptor(slot, held)),
        Some("positions") => items(at(descriptor, "landings")).iter().for_each(|landing| held_in_descriptor(landing, held)),
        Some("handle") => {
            if let Some(old) = at(descriptor, "old") {
                held_in_descriptor(old, held);
            }
        }
        Some("nodePosition") => {
            for (_, edge) in pairs(at(descriptor, "edges")) {
                items(at(edge, "landings")).iter().for_each(|landing| held_in_descriptor(landing, held));
            }
        }
        Some("recordValue") => {
            if let Some(value) = at(descriptor, "value") {
                held_in_value(value, held);
            }
        }
        _ => {}
    }
}

fn held_in_value(value: &Js, held: &mut Vec<HeldDeclaration>) {
    match text(at(value, "kind")) {
        Some("record") => {
            if let Some(binding) = at(value, "binding") {
                held_in_descriptor(binding, held);
            }
        }
        Some("list") => items(at(value, "of")).iter().for_each(|item| held_in_value(item, held)),
        Some("map") => pairs(at(value, "of")).iter().for_each(|(_, item)| held_in_value(item, held)),
        _ => {}
    }
}

/// The bytes of recorded values a parked run had spent (none for a state
/// that names none).
pub(crate) fn recorded_value_bytes(state: &Json) -> usize {
    let Ok(state) = crate::env::decode(state) else { return 0 };
    match at(&state, "recordedValueBytes") {
        Some(Js::Number(n)) if n.is_finite() && *n >= 0.0 => *n as usize,
        _ => 0,
    }
}

/// The seed a parked run drew from: a state that names none (it parked
/// before it drew, or before the release that draws) takes the host's.
pub(crate) fn draws_in(state: &Json, host_seed: Option<u64>) -> crate::random::Draws {
    let kept = crate::env::decode(state).ok().and_then(|state| match at(&state, "randomSeed") {
        Some(Js::Number(n)) => crate::random::seed_of(*n),
        _ => None,
    });
    match kept {
        Some(seed) => crate::random::Draws::new(Some(seed), true),
        None => crate::random::Draws::new(host_seed, false),
    }
}

/// `{version: 1, address, bindingName, presenceBind?, scopeChain}`: a
/// `sleep`'s park.
pub(crate) async fn parked_state(run: &Run<'_>, address: &str, presence: Option<&str>, scope: &Rc<Scope>) -> Result<Js, Failure> {
    park_state(run, address, presence, Leaf::Timer { presence: presence.is_some() }, scope).await
}

/// `{version: 1, address, bindingName: null, suspended: true, journal,
/// scopeChain}`, as `suspendFlow` writes it: the journal every call the
/// statement has handed back, those a re-run had still to replay among them.
pub(crate) async fn suspended_state(run: &Run<'_>, address: &str, scope: &Rc<Scope>) -> Result<Js, Failure> {
    let journal = run.call_sites.borrow().last().map(|site| site.calls.borrow().journal()).unwrap_or_default();
    park_state(run, address, None, Leaf::Suspended(&journal), scope).await
}

/// The scopes root first, as one park writes them.
fn scope_chain(run: &Run<'_>, scope: &Rc<Scope>, park: &mut ParkWriter) -> Result<Js, Failure> {
    let chain = scope.chain_from_root();
    park.carries_chain(&chain);
    Ok(Js::array(chain.iter().map(|s| serialize_scope(run, s, park)).collect::<Result<_, _>>()?))
}

/// `serializeCallRecords`: a statement's finished calls, by index.
fn serialize_journal(run: &Run<'_>, journal: &[(usize, CallRecord)], park: &mut ParkWriter) -> Result<Js, Failure> {
    let mut events = Vec::with_capacity(journal.len());
    for (index, record) in journal {
        let value = match &record.value {
            Some(binding) => serialize_binding(run, "", binding, park)?,
            None => Js::Null,
        };
        let mut event = vec![("index", Js::Number(*index as f64)), ("value", value), ("next", Js::Number(record.next as f64))];
        if let Some(key) = &record.key {
            event.push(("key", Js::str(key.clone())));
        }
        events.push(object_of(event));
    }
    Ok(Js::array(events))
}

/// `serializeBoundary`: a live body boundary as a park keeps it.
fn serialize_boundary(run: &Run<'_>, boundary: &Boundary, park: &mut ParkWriter) -> Result<Js, Failure> {
    let kind = |k: &str| ("kind", Js::str(k));
    Ok(match boundary {
        Boundary::Call { site, index, next, callee } => {
            let journal = site.calls.borrow().finished();
            object_of(vec![
                kind("call"),
                ("index", Js::Number(*index as f64)),
                ("next", Js::Number(*next as f64)),
                ("callee", Js::str(callee.clone())),
                ("journal", serialize_journal(run, &journal, park)?),
                ("scopeChain", scope_chain(run, &site.scope, park)?),
            ])
        }
        Boundary::Member { site, index, next, member, op } => {
            let journal = site.calls.borrow().finished();
            object_of(vec![
                kind("member"),
                ("index", Js::Number(*index as f64)),
                ("next", Js::Number(*next as f64)),
                ("member", Js::Number(*member as f64)),
                // The op, by its span among the calls of the statement the
                // caller's address names.
                ("op", object_of(vec![("span", crate::code::span_js(op.span))])),
                ("journal", serialize_journal(run, &journal, park)?),
                ("scopeChain", scope_chain(run, &site.scope, park)?),
            ])
        }
        Boundary::Arm { arm, body } => object_of(vec![kind("arm"), ("arm", Js::Number(*arm as f64)), ("body", code_ref(&body.path))]),
    })
}

/// One binding written alone, as its own park that knows the program's
/// files (`serializeBinding(value, this.newPark())`): a branch's returned
/// value.
pub(crate) fn serialize_alone(run: &Run<'_>, binding: &Binding) -> Result<Js, Failure> {
    one_park(|park| serialize_binding(run, "", binding, park))
}

/// One binding written for another run to stand on alone (a `fire`'s
/// argument): as `serialize_alone` writes it, except that a record names
/// its system even where it is the run's own event or was read off the
/// event's source, which a park leaves to the run it resumes, and carries
/// none of the waits this run opened, which are this run's.
pub(crate) fn serialize_standing_alone(run: &Run<'_>, binding: &Binding) -> Result<Js, Failure> {
    one_park(|park| {
        park.standing_alone = true;
        serialize_binding(run, "", binding, park)
    })
}

/// One binding written alone by a park that knows no program
/// (`serializeBinding(value)`, a bare `newParkWriter()`): a collection op's
/// kept member and its start. Such a park takes any scope nested in none
/// for a file's, and names no library.
pub(crate) fn serialize_alone_plain(run: &Run<'_>, binding: &Binding) -> Result<Js, Failure> {
    one_park(|park| {
        park.plain = true;
        serialize_binding(run, "", binding, park)
    })
}

/// One member's answer (run.ts `memberAnswerPark`): a park
/// that names the live scopes the op's statement runs in (`chain`, its
/// file's left out) by their place in it rather than copying them — a
/// closure the member returns holds its scope by reference, so a copy
/// would hand the resumed run a closure writing a copy of what the
/// movement reads.
pub(crate) fn serialize_naming_chain(run: &Run<'_>, binding: &Binding, chain: &[Rc<Scope>]) -> Result<Js, Failure> {
    one_park(|park| {
        for (id, scope) in chain.iter().enumerate() {
            park.scope_ids.push((scope.clone(), id, None));
        }
        park.carries_chain(chain);
        serialize_binding(run, "", binding, park)
    })
}

/// A completed branch's exports (`serializeBranchExport`): one stored
/// state, so ONE park writes every name — a handle or node two of them hold
/// is written once and referenced after — the returned value first, as the
/// name the join reads back on its own: its descriptors hold every first
/// sighting, so it never refers into a name that is not read.
pub(crate) fn serialize_together(run: &Run<'_>, bindings: &[(String, Binding)]) -> Result<Js, Failure> {
    let mut ordered: Vec<&(String, Binding)> = bindings.iter().collect();
    ordered.sort_by_key(|(name, _)| name != crate::run::RETURN_SLOT);
    one_park(|park| {
        let mut out = JsObject::new();
        for (name, binding) in &ordered {
            out.set(name.clone(), serialize_binding(run, "", binding, park)?);
        }
        Ok(Js::object(out))
    })
}

/// What one park has written (`ParkWriter`): the nodes, numbered as first
/// reached and held so they outlive the writing that numbers them; and the
/// write handles, each written once (a handle is held by reference: an
/// in-place write and `refresh` move it under every name that holds it).
/// A handle is numbered only when it is reached a second time, and its
/// FIRST descriptor carries that `id` (last, as serialize.ts back-patches
/// it), so a park that holds each handle once writes exactly the bytes it
/// always did.
#[derive(Default)]
pub(crate) struct ParkWriter {
    nodes: Vec<Rc<RefCell<crate::bindings::Node>>>,
    /// Each handle written so far, in first-sighting order, with its number
    /// once a second sighting gave it one.
    handles: Vec<(Rc<Handle>, Option<usize>)>,
    handle_ids: usize,
    /// The numbers an earlier pass over the same state gave: what each
    /// handle's first descriptor says (`id`).
    known: Vec<(Rc<Handle>, usize)>,
    /// Each scope a closure held, by its number (`scopeIds`), with the link
    /// to the scope it is nested in that its chain copies say (`parent`). A
    /// scope is numbered the first time a closure reaches it, so a park
    /// holding none writes exactly the bytes it always did.
    scope_ids: Vec<(Rc<Scope>, usize, Option<Js>)>,
    /// The scopes a parked chain has written a copy of (`scopeCopies`).
    scope_copied: Vec<Rc<Scope>>,
    /// The scopes a parked chain carries, or will (`chainScopes`): a closure
    /// that holds one names it, and never writes it a second time.
    chain_scopes: Vec<Rc<Scope>>,
    /// The numbers an earlier pass gave each scope: what every chain copy of
    /// it says (`id`, `parent`). The TypeScript back-patches a copy written
    /// before its scope was numbered; this engine writes the state again.
    known_scopes: Vec<(Rc<Scope>, usize, Option<Js>)>,
    /// A park that knows no program (a bare `newParkWriter()`): a scope is a
    /// file's when it is nested in none, and its link names no library.
    plain: bool,
    /// What is written is for another run (`serialize_standing_alone`).
    standing_alone: bool,
    /// The names held outside a file's scope whose declaration or saved
    /// type this park does not know: while any is, the state says nothing
    /// of held types (`heldTypes`).
    undeclared: Vec<String>,
}

impl ParkWriter {
    /// `carriesChain`.
    fn carries_chain(&mut self, chain: &[Rc<Scope>]) {
        for scope in chain {
            if !self.chain_scopes.iter().any(|s| Rc::ptr_eq(s, scope)) {
                self.chain_scopes.push(scope.clone());
            }
        }
    }

    /// `isFileScopeIn`.
    fn is_file_scope(&self, scope: &Scope) -> bool {
        if self.plain { scope.outer().is_none() } else { scope.is_file_scope() }
    }

    fn scope_id(&self, scope: &Rc<Scope>) -> Option<usize> {
        self.scope_ids.iter().find(|(s, _, _)| Rc::ptr_eq(s, scope)).map(|(_, id, _)| *id)
    }
}

/// One park, written whole. The TypeScript back-patches a handle's `id`
/// onto its first descriptor when a later sighting numbers it; this
/// engine's descriptors are built immutably, so a state whose handles were
/// numbered is written again, each first descriptor then saying the number
/// the first pass gave it (the walk is the same, so the numbers are).
fn one_park(write: impl Fn(&mut ParkWriter) -> Result<Js, Failure>) -> Result<Js, Failure> {
    let mut park = ParkWriter::default();
    let written = write(&mut park)?;
    let known: Vec<(Rc<Handle>, usize)> = park.handles.into_iter().filter_map(|(handle, id)| id.map(|id| (handle, id))).collect();
    // A copy of a numbered scope written before it was numbered says its
    // number only on the second pass; one written after says it on both.
    let renumber_scopes = park.scope_ids.iter().any(|(scope, _, _)| park.scope_copied.iter().any(|s| Rc::ptr_eq(s, scope)));
    if known.is_empty() && !renumber_scopes {
        return Ok(written);
    }
    write(&mut ParkWriter { known, known_scopes: park.scope_ids, plain: park.plain, standing_alone: park.standing_alone, ..ParkWriter::default() })
}

/// The number `written` has in this park, numbering it if it is new.
fn number(park: &mut ParkWriter, written: Rc<RefCell<crate::bindings::Node>>) -> Result<usize, usize> {
    match park.nodes.iter().position(|p| Rc::ptr_eq(p, &written)) {
        Some(id) => Err(id),
        None => {
            park.nodes.push(written);
            Ok(park.nodes.len() - 1)
        }
    }
}

/// `serializeScope`: a chain copy of one scope — its own bindings, and,
/// when a closure holds it by number, that number and the scope it is nested
/// in. A file's own scope is written as it always was, never numbered.
fn serialize_scope(run: &Run<'_>, scope: &Rc<Scope>, park: &mut ParkWriter) -> Result<Js, Failure> {
    // Registered before its bindings are written: a closure in it holds it,
    // and names it.
    if !park.is_file_scope(scope) && !park.scope_copied.iter().any(|s| Rc::ptr_eq(s, scope)) {
        park.scope_copied.push(scope.clone());
    }
    let mut members = vec![("bindings", Js::object(write_bindings(run, scope, park)?))];
    if !park.is_file_scope(scope) {
        let numbered = park.known_scopes.iter().chain(park.scope_ids.iter()).find(|(s, _, _)| Rc::ptr_eq(s, scope)).map(|(_, id, parent)| (*id, parent.clone()));
        if let Some((id, parent)) = numbered {
            members.push(("id", Js::Number(id as f64)));
            if let Some(parent) = parent {
                members.push(("parent", parent));
            }
        }
    }
    Ok(object_of(members))
}

/// One scope's OWN bindings (`writeBindings`), an import named by its slot.
/// A file's own scope is itself made again from the program on resume
/// (including its plain values, which run again), so its names carry no
/// declaration. A name copied from it into a flat scope is another matter:
/// the copy is saved and read back, so it carries one unless it is of a kind
/// a resume makes again (`Binding::made_again_by_resume`).
fn write_bindings(run: &Run<'_>, scope: &Rc<Scope>, park: &mut ParkWriter) -> Result<JsObject, Failure> {
    let held = !park.is_file_scope(scope);
    let mut bindings = JsObject::new();
    for (name, binding, declared) in scope.own_declared() {
        let descriptor = serialize_binding(run, &name, &binding, park)?;
        let descriptor = if held { with_declared(run, &name, descriptor, &declared, park) } else { descriptor };
        bindings.set(name.clone(), descriptor);
    }
    Ok(bindings)
}

/// A held name's descriptor with `declared: { file?, at: [line, col],
/// type? }`: where the program declared it and the type a resume checks it
/// as (absent: the checker wrote none). A name whose declaration or type
/// is not known is written as it always was, and noted.
fn with_declared(run: &Run<'_>, name: &str, descriptor: Js, held: &Held, park: &mut ParkWriter) -> Js {
    // What another run stands on was declared in this run's text, which
    // need not be the text the other run runs: no place of it crosses.
    if park.standing_alone {
        return descriptor;
    }
    let declared = match held {
        Held::At(declared) => Some(declared),
        // A file's own binding of a kind a resume makes again from the
        // program, not from saved data (`Binding::made_again_by_resume`):
        // no saved type of it can matter to the check.
        Held::MadeAgain => return descriptor,
        // The engine's return slot, where the program binds no name spelled
        // as it is (a backtick-quoted parameter can be): no code the check
        // reads names it. Any other unknown name, a nested call's hidden one
        // included, withholds the marker; a nested call that waits is
        // refused, so none of those is ever held.
        Held::Unknown if name == crate::run::RETURN_SLOT && run.checked.declares_no(name) => return descriptor,
        Held::Unknown => None,
    };
    let Some((declared, written)) = declared.and_then(|d| Some((d, run.checked.saved_type(name, d)?))) else {
        park.undeclared.push(name.to_string());
        return descriptor;
    };
    let Js::Object(object) = &descriptor else {
        park.undeclared.push(name.to_string());
        return descriptor;
    };
    let mut members = with_file(Vec::new(), &declared.file);
    members.push(("at", Js::array(vec![Js::Number(declared.at.0 as f64), Js::Number(declared.at.1 as f64)])));
    if let Some(written) = written {
        members.push(("type", crate::env::js_of_json(&written)));
    }
    let mut object = JsObject::clone_of(object);
    object.set("declared".into(), object_of(members));
    Js::object(object)
}

/// `scopeRefOf`: where a numbered scope is — by number, or a file's by its
/// file.
fn scope_ref_of(park: &ParkWriter, scope: &Rc<Scope>) -> Result<Js, Failure> {
    if park.is_file_scope(scope) {
        let file = if park.plain { None } else { scope.own_file() };
        return Ok(file_link(file.unwrap_or(&crate::program::DeclaringFile::Root)));
    }
    let id = park.scope_id(scope).ok_or_else(|| Failure::engine("MOVENG_RUNTIME", "park: a scope was named before it was numbered".to_string()))?;
    Ok(object_of(vec![("kind", Js::str("scopeRef")), ("id", Js::Number(id as f64))]))
}

/// `{kind: 'file', file?}`: a file's own scope, found again in the
/// re-parsed program.
fn file_link(file: &crate::program::DeclaringFile) -> Js {
    object_of(with_file(vec![("kind", Js::str("file"))], file))
}

/// `scopeLinkOf`: the scope a body closure holds, as the park writes it — by
/// number when the park has numbered it or a chain carries it, a file's by
/// its file, and otherwise written here, once. Numbering a scope numbers the
/// scopes it is nested in, up to its file's.
fn scope_link_of(run: &Run<'_>, scope: &Rc<Scope>, park: &mut ParkWriter) -> Result<Js, Failure> {
    if park.is_file_scope(scope) || park.scope_id(scope).is_some() {
        return scope_ref_of(park, scope);
    }
    let id = park.scope_ids.len();
    park.scope_ids.push((scope.clone(), id, None));
    let outer = scope.outer().cloned();
    let parent = match &outer {
        Some(outer) => Some(scope_link_of(run, outer, park)?),
        None => None,
    };
    // The copies say where it is nested by reference: the scope it is nested
    // in is numbered now, and written once wherever it was.
    let parent_ref = match &outer {
        Some(outer) => Some(scope_ref_of(park, outer)?),
        None => None,
    };
    if let Some(slot) = park.scope_ids.iter_mut().find(|(s, _, _)| Rc::ptr_eq(s, scope)) {
        slot.2 = parent_ref;
    }
    let reference = object_of(vec![("kind", Js::str("scopeRef")), ("id", Js::Number(id as f64))]);
    if park.scope_copied.iter().any(|s| Rc::ptr_eq(s, scope)) || park.chain_scopes.iter().any(|s| Rc::ptr_eq(s, scope)) {
        return Ok(reference);
    }
    let mut members = vec![("kind", Js::str("scope")), ("id", Js::Number(id as f64))];
    if let Some(parent) = parent {
        members.push(("parent", parent));
    }
    members.push(("bindings", Js::object(write_bindings(run, scope, park)?)));
    Ok(object_of(members))
}

/// `serializeBinding`, for the kinds this engine binds.
fn serialize_binding(run: &Run<'_>, name: &str, binding: &Binding, park: &mut ParkWriter) -> Result<Js, Failure> {
    let kind = |k: &str| ("kind", Js::str(k));
    Ok(match binding {
        Binding::Node(node) => {
            // Numbered before its edges are walked: an edge back here is a
            // reference, not another lap.
            let id = match number(park, node.clone()) {
                Ok(id) => id,
                Err(id) => return Ok(object_of(vec![kind("nodeRef"), ("id", Js::Number(id as f64))])),
            };
            let node = node.borrow();
            let mut edges = JsObject::new();
            for (name, edge) in &node.edges {
                let landings: Vec<Js> = edge.landings.iter().map(|l| serialize_binding(run, "", l, park)).collect::<Result<_, _>>()?;
                let mut descriptor = vec![kind("landed"), ("landings", Js::array(landings))];
                if let Some(shape) = &edge.shape {
                    descriptor.push(("landing", landing_shape_js(shape)));
                }
                edges.set(name.clone(), object_of(descriptor));
            }
            let mut provenance = JsObject::new();
            for (field, trail) in &node.field_provenance {
                provenance.set(field.clone(), provenance_of(run, trail));
            }
            let mut members = vec![
                kind("nodePosition"),
                ("id", Js::Number(id as f64)),
                ("fields", Js::object(JsObject::clone_of(&node.fields))),
                ("fieldOrder", Js::array(node.field_order.iter().map(|f| Js::str(f.clone())).collect())),
            ];
            if let Some(files) = crate::file::file_fields_of(&node.fields) {
                members.push(("fileFields", files));
            }
            members.push(("fieldProvenance", Js::object(provenance)));
            if let Some(edge) = &node.landed_on {
                members.push(("landedOn", Js::str(edge.clone())));
            }
            members.push(("edges", Js::object(edges)));
            // Only an extraction call's record has any, and the park keeps
            // them as an extracted record's descriptor does.
            if !node.resources.is_empty() {
                members.push(("resources", Js::array(node.resources.clone())));
            }
            object_of(members)
        }
        Binding::Tuple(slots) => {
            let slots: Vec<Js> = slots.iter().map(|slot| serialize_binding(run, "", slot, park)).collect::<Result<_, _>>()?;
            object_of(vec![kind("tuple"), ("slots", Js::array(slots))])
        }
        // Its body rides across as AST, its capture by the ordinary rules.
        // One bound at a file's top level: a declaration of the program,
        // written by its name (and its library) and found again there,
        // never its body or the file scope it holds.
        Binding::Closure(closure) if closure.file_name.is_some() => {
            let name = closure.file_name.clone().unwrap_or_default();
            object_of(with_file(vec![kind("fileClosure"), ("name", Js::str(name))], &closure.captured.written_in()))
        }
        // One written in a body holds its scope by reference: its code, an
        // empty capture, and a link to the scope (`scope`).
        Binding::Closure(closure) if closure.by_reference => {
            let mut members = vec![kind("closure"), ("closure", code_ref(&closure.code.path)), ("captured", Js::object(JsObject::new()))];
            if let Some(name) = &closure.self_name {
                members.push(("self", Js::str(name.clone())));
            }
            members.push(("scope", scope_link_of(run, &closure.captured, park)?));
            object_of(members)
        }
        Binding::Closure(closure) => {
            let mut members = vec![kind("closure"), ("closure", code_ref(&closure.code.path)), ("captured", serialize_captured(run, &closure.captured, park)?)];
            if let Some(name) = &closure.self_name {
                members.push(("self", Js::str(name.clone())));
            }
            object_of(members)
        }
        Binding::Event if park.standing_alone => return serialize_binding(run, name, &run.event_record()?, park),
        Binding::Event => object_of(vec![kind("event")]),
        Binding::Instance(instance) => object_of(vec![kind("instance"), ("instance", identity(instance))]),
        // A credential's mark is not parked: a resume re-derives it from the
        // re-parsed import, by its slot name, as it does the binding.
        Binding::Opaque { .. } => object_of(vec![kind("opaque"), ("what", Js::str("import")), ("name", Js::str(name))]),
        // Code refs: the name, and the library it is declared in, where a
        // resume finds it again (serialize.ts `declaringFile`).
        Binding::Movement(movement) => object_of(with_file(vec![kind("movement"), ("name", Js::str(movement.name.clone()))], &movement.file)),
        // One declared in a body has no name to re-resolve by: its
        // declaration's place does.
        Binding::Shape(shape) if shape.local => match &shape.path {
            Some(path) => object_of(vec![kind("localShape"), ("declaration", code_ref(path))]),
            None => return Err(Failure::engine("MOVENG_RUNTIME", format!("park: the body-local node '{}' has no place in the program", shape.declared.declaration.name))),
        },
        Binding::Shape(shape) => object_of(with_file(vec![kind("shape"), ("name", Js::str(shape.declared.declaration.name.clone()))], &shape.declared.file)),
        // The form 0.18.0 wrote, so an older engine resumes the run: the
        // import's name. `plugin` is one member more, which that reader
        // ignores; it is the identity when the holding name is not an import.
        Binding::Plugin(registered) => object_of(vec![kind("opaque"), ("what", Js::str("a plugin")), ("name", Js::str(name)), ("plugin", Js::str(registered.clone()))]),
        Binding::Handle(handle) => {
            // Reached again: a reference to the one handle, numbered now.
            if let Some(slot) = park.handles.iter().position(|(h, _)| Rc::ptr_eq(h, handle)) {
                let id = match park.handles[slot].1 {
                    Some(id) => id,
                    None => {
                        let id = park.handle_ids;
                        park.handle_ids += 1;
                        park.handles[slot].1 = Some(id);
                        id
                    }
                };
                return Ok(object_of(vec![kind("handleRef"), ("id", Js::Number(id as f64))]));
            }
            // Registered before its `old` is walked, as a node is before its
            // edges.
            park.handles.push((handle.clone(), None));
            let mut members = vec![
                kind("handle"),
                ("handle", handle.record().object.clone()),
                ("targetType", Js::str(handle.target_type.clone())),
                ("graph", object_of(vec![kind("instance"), ("instance", identity(&handle.graph))])),
            ];
            // The record before its write (`-[:@old]->`), itself a handle; a
            // rehearsed write's is the handle itself, which JSON cannot nest.
            match handle.old() {
                crate::bindings::Old::Nothing => {}
                crate::bindings::Old::Itself => members.push(("oldIsSelf", Js::Bool(true))),
                crate::bindings::Old::Was(old) => members.push(("old", serialize_binding(run, "", &Binding::Handle(old), park)?)),
            }
            if let Some((_, id)) = park.known.iter().find(|(h, _)| Rc::ptr_eq(h, handle)) {
                members.push(("id", Js::Number(*id as f64)));
            }
            let waits = handle.waits.borrow();
            if !waits.is_empty() && !park.standing_alone {
                members.push(("waits", Run::waits_js(&waits)));
            }
            object_of(members)
        }
        // `holdsRecords` recurses through a value that holds itself until
        // V8's stack runs out: the park fails as the TypeScript's does.
        Binding::Value(value) if crate::js::holds_itself(&value.value) => {
            return Err(Failure::Engine { class: crate::eval::ErrorClass::RangeError, message: crate::js::stack_overflow().message });
        }
        // A value that holds a record or a file anywhere is written down to
        // them (`holdsEngineValues`, `serializeValue`).
        Binding::Value(value) if crate::record::holds_records(&value.value) || crate::file::holds_file(&value.value) => {
            let mut descriptor = vec![kind("recordValue"), ("value", serialize_value(run, &value.value, park)?)];
            if let Some(trail) = &value.trail {
                descriptor.push(("provenance", provenance_of(run, trail)));
            }
            if value.many {
                descriptor.push(("many", Js::Bool(true)));
            }
            object_of(descriptor)
        }
        Binding::Value(value) => {
            // `assertJsonSerializable`: the value as it will come back.
            let mut descriptor = vec![kind("value"), ("value", json_serializable(&value.value, "value binding")?)];
            if let Some(trail) = &value.trail {
                descriptor.push(("provenance", provenance_of(run, trail)));
            }
            if value.many {
                descriptor.push(("many", Js::Bool(true)));
            }
            object_of(descriptor)
        }
        // A record a pick bound (`top = FIRST(…)`): admission refuses every
        // park inside a block, so no hop alias reaches here. Its read is
        // named only when it is not the event's source (the TypeScript binds
        // none there), and a pick keeps no edge properties. The read is its
        // system's identity: a record a library returned names a connection
        // no scope of the caller's holds.
        Binding::Landed(landed) => {
            let mut descriptor = vec![kind("sourcePosition"), ("position", json_round_trip(&landed.position()))];
            if let Some(properties) = &landed.edge_properties {
                descriptor.push(("edgeProperties", json_round_trip(properties)));
            }
            if let Some(declared) = landed.declared() {
                descriptor.push(("declaredType", Js::str(declared)));
            }
            if !landed.unread_fields().is_empty() {
                descriptor.push(("unknown", Js::array(landed.unread_fields().iter().map(|name| Js::str(name.clone())).collect())));
            }
            let from_source = run.source.borrow().as_ref().is_some_and(|source| Rc::ptr_eq(&source.read, &landed.read));
            if !from_source || park.standing_alone {
                let graph = &landed.read.graph;
                descriptor.push(("read", object_of(vec![("instanceName", Js::str(graph.name.clone())), ("instance", identity(graph))])));
            }
            let waits = landed.waits.borrow();
            if !waits.is_empty() && !park.standing_alone {
                descriptor.push(("waits", Run::waits_js(&waits)));
            }
            object_of(descriptor)
        }
        Binding::Positions(landings) => {
            let landings: Vec<Js> = landings.iter().map(|l| serialize_binding(run, "", l, park)).collect::<Result<_, _>>()?;
            object_of(vec![kind("positions"), ("landings", Js::array(landings))])
        }
        // Data only: the binding object as it stands.
        Binding::ShapePosition(_) | Binding::Resource(_) => {
            crate::record::data_object(binding).expect("a shape position and a resource are data")
        }
        // The extraction ran: its output is data, never run again.
        Binding::Extracted { emission, root, .. } => object_of(vec![
            kind(if *root { "extractRoot" } else { "extractPosition" }),
            ("emission", emission.descriptor(&|id| run.origin(id))),
        ]),
    })
}

/// Code, as a park names it: its place in the pinned program (an engine AST
/// path, crate::program `in_file`), read back by crate::code.
fn code_ref(path: &str) -> Js {
    Js::str(path)
}

/// `declaringFile`: a library's path beside a code ref declared there; the
/// root program's says none.
fn with_file<'k>(mut members: Vec<(&'k str, Js)>, file: &crate::program::DeclaringFile) -> Vec<(&'k str, Js)> {
    if let crate::program::DeclaringFile::Library(path) = file {
        members.push(("file", Js::str(path.clone())));
    }
    members
}

/// A captured scope (`captured`, a flat `Map`), each binding by the
/// ordinary rules, an import named by its slot.
fn serialize_captured(run: &Run<'_>, captured: &Rc<Scope>, park: &mut ParkWriter) -> Result<Js, Failure> {
    let mut out = JsObject::new();
    for (name, binding, declared) in captured.own_declared() {
        let descriptor = serialize_binding(run, &name, &binding, park)?;
        out.set(name.clone(), with_declared(run, &name, descriptor, &declared, park));
    }
    Ok(Js::object(out))
}

/// `serializeValue`: a record as its own descriptor, a file as one (its
/// descriptor), a list or a map walked, anything else data.
fn serialize_value(run: &Run<'_>, value: &Js, park: &mut ParkWriter) -> Result<Js, Failure> {
    crate::deep::walking(|| serialize_value_step(run, value, park))
}

fn serialize_value_step(run: &Run<'_>, value: &Js, park: &mut ParkWriter) -> Result<Js, Failure> {
    if let Some(record) = crate::record::binding_of(value) {
        return Ok(object_of(vec![("kind", Js::str("record")), ("binding", serialize_binding(run, "", &record, park)?)]));
    }
    Ok(match value {
        // The file itself: the wire hands the host its id, and the host parks
        // the descriptor it keeps.
        Js::File(_) => object_of(vec![("kind", Js::str("file")), ("file", value.clone())]),
        Js::Array(list) => {
            let of = list.items().iter().map(|item| serialize_value(run, item, park)).collect::<Result<Vec<_>, _>>()?;
            object_of(vec![("kind", Js::str("list")), ("of", Js::array(of))])
        }
        Js::Object(dict) => {
            let mut of = JsObject::new();
            for (key, item) in dict.entries() {
                of.set(key.clone(), serialize_value(run, item, park)?);
            }
            object_of(vec![("kind", Js::str("map")), ("of", Js::object(of))])
        }
        other => object_of(vec![("kind", Js::str("data")), ("value", json_serializable(other, "value binding")?)]),
    })
}

/// `assertJsonSerializable`: the value as `JSON.parse(JSON.stringify(…))`
/// hands it back.
fn json_serializable(value: &Js, at: &str) -> Result<Js, Failure> {
    // A record left in a value no `holdsRecords` walk reaches (under an
    // object a filing gave a prototype): the TypeScript writes its binding
    // object's own keys as data — the event's, a block's returned records',
    // as this does; any other holds what only the TypeScript engine has.
    if let Err(kind) = crate::js::try_json_stringify(value, 0) {
        return Err(Failure::unreproduced(&format!("{at}: parking a record ({}) as the data of its binding object", crate::record::describe_kind(&kind)), "the TypeScript engine writes its read seam and schema"));
    }
    Ok(json_round_trip(value))
}

/// A `LocalLandingShape` as the object a park stores.
fn landing_shape_js(shape: &LandingShape) -> Js {
    let mut edges = JsObject::new();
    for (name, nested) in &shape.edges {
        edges.set(name.clone(), landing_shape_js(nested));
    }
    object_of(vec![("fields", Js::array(shape.fields.iter().map(|f| Js::str(f.clone())).collect())), ("edges", Js::object(edges))])
}

/// `landingShapeOf`: a stored `landing`, or a legacy `landingShape` (the
/// nested names alone, no fields).
pub(crate) fn landing_shape_of(edge: &Js) -> Option<LandingShape> {
    fn read(shape: &Js) -> LandingShape {
        LandingShape {
            fields: items(at(shape, "fields")).iter().filter_map(|f| text(Some(f)).map(String::from)).collect(),
            edges: pairs(at(shape, "edges")).iter().map(|(name, nested)| (name.clone(), read(nested))).collect(),
        }
    }
    fn legacy(shape: &Js) -> LandingShape {
        LandingShape { fields: Vec::new(), edges: pairs(Some(shape)).iter().map(|(name, nested)| (name.clone(), legacy(nested))).collect() }
    }
    match (at(edge, "landing"), at(edge, "landingShape")) {
        (Some(shape), _) => Some(read(shape)),
        (None, Some(shape)) => Some(legacy(shape)),
        (None, None) => None,
    }
}

/// `serializeInstanceIdentity`.
pub(crate) fn identity(instance: &InstanceBinding) -> Js {
    let mut identity = vec![("name", Js::str(instance.name.clone())), ("adapterSlug", Js::str(instance.adapter_slug.clone()))];
    if let Some(credential) = &instance.credential_name {
        identity.push(("credentialName", Js::str(credential.clone())));
    }
    if !instance.construction_config.is_empty() {
        let mut config = JsObject::new();
        for (k, v) in &instance.construction_config {
            config.set(k.clone(), Js::str(v.clone()));
        }
        identity.push(("constructionConfig", Js::object(config)));
    }
    object_of(identity)
}

/// A trail as the TypeScript's `Provenance`: the origins themselves.
pub(crate) fn provenance_of(run: &Run<'_>, trail: &Trail) -> Js {
    let origin = |id: &u32| run.origin(*id);
    let mut provenance = vec![("origins", Js::array(trail.origins.iter().map(origin).collect()))];
    if let Some(direct) = &trail.direct {
        provenance.push(("direct", origin(direct)));
    }
    object_of(provenance)
}

/// Why this engine does not resume `state` (on the eval wire), or `None`
/// when it does: a state of version 1 whose `suspended`, when present, is
/// `true`, and whose scopes, frames and journal hold only the binding kinds
/// this engine rebuilds (crate::resume) — every kind serialize.ts writes
/// but a block meta-node, which no run of either engine makes — and whose
/// code (a closure, an arm's body, a kept walk, a body-local declaration)
/// reads back as the syntax tree it rides as.
pub fn resume_refusal(state: &Json) -> Option<String> {
    resume_refusal_in(state, None)
}

/// What a code reference is read against: the pinned program and its
/// libraries, once the run has them. Without it only the shape of a reference
/// is checked (a place named as text).
pub type Cx<'a> = Option<&'a crate::program::Checked>;

/// `resume_refusal`, and with the pinned program at hand also that every code
/// the state names is there: a place that holds no such code, or a library
/// the program does not link, is a state of another program, refused before
/// the run starts rather than partway through it.
pub fn resume_refusal_in(state: &Json, cx: Cx) -> Option<String> {
    let Ok(state) = crate::env::decode(state) else { return Some("resume_state_does_not_read".into()) };
    if !matches!(at(&state, "version"), Some(Js::Number(n)) if *n == PARK_STATE_VERSION || *n == PARK_STATE_VERSION_0_13) {
        return Some("resume_state_version".into());
    }
    if at(&state, "suspended").is_some_and(|suspended| !matches!(suspended, Js::Bool(true))) {
        return Some("resume_state_suspended".into());
    }
    let scopes = at(&state, "scopeChain").cloned().unwrap_or(Js::Undefined);
    let frames = at(&state, "frames").cloned().unwrap_or(Js::Undefined);
    let journal = at(&state, "journal").cloned().unwrap_or(Js::Undefined);
    // The lists a state's reader walks (its scopes, frames and journals, a
    // frame's own): one that is not a list is a state the TypeScript does
    // not read either.
    let listed = |value: &Js| matches!(value, Js::Undefined | Js::Array(_));
    let frames_listed = match &frames {
        Js::Array(list) => list.items().iter().all(|frame| {
            ["journal", "scopeChain"].iter().all(|key| listed(at(frame, key).unwrap_or(&Js::Undefined)))
        }),
        other => listed(other),
    };
    if !listed(&scopes) || !listed(&journal) || !frames_listed {
        return Some("resume_state_does_not_read".into());
    }
    // A value's own data is the host's, never a descriptor: only the
    // descriptors' kinds are read, each by the structure its kind has
    // (park_state.ts), never by a key name — the names of bindings, captures
    // and edges are the author's.
    let captured = at(&state, "captured").cloned().unwrap_or(Js::Undefined);
    if !listed(&captured) || at(&state, "eventWaits").is_some_and(|waits| crate::waits::waits_of_js(waits).is_none()) {
        return Some("resume_state_does_not_read".into());
    }
    scopes_refusal(cx, &scopes)
        .or_else(|| frames_refusal(cx, &frames))
        .or_else(|| journal_refusal(cx, &journal))
        .or_else(|| items(Some(&captured)).iter().find_map(|value| descriptor_refusal(cx, value)))
}

const NOT_READ: &str = "resume_state_code_does_not_read";

fn scopes_refusal(cx: Cx, chain: &Js) -> Option<String> {
    items(Some(chain)).iter().find_map(|scope| map_refusal(cx, at(scope, "bindings")).or_else(|| at(scope, "parent").and_then(|x| scope_link_refusal(cx, x))))
}

/// A scope link a closure holds, or a numbered scope's parent: a written
/// scope's bindings and parent read as theirs do; a reference or a file's
/// scope holds nothing.
fn scope_link_refusal(cx: Cx, link: &Js) -> Option<String> {
    match text(at(link, "kind")) {
        Some("scope") if id_of(at(link, "id")).is_some() => {
            map_refusal(cx, at(link, "bindings")).or_else(|| at(link, "parent").and_then(|x| scope_link_refusal(cx, x)))
        }
        Some("scopeRef") if id_of(at(link, "id")).is_some() => None,
        Some("file") => None,
        _ => Some("resume_state_does_not_read".into()),
    }
}

fn journal_refusal(cx: Cx, journal: &Js) -> Option<String> {
    items(Some(journal)).iter().find_map(|event| match at(event, "value") {
        None | Some(Js::Null) | Some(Js::Undefined) => None,
        Some(value) => descriptor_refusal(cx, value),
    })
}

fn frames_refusal(cx: Cx, frames: &Js) -> Option<String> {
    items(Some(frames)).iter().find_map(|frame| match text(at(frame, "kind")) {
        Some("call" | "member") => scopes_refusal(cx, at(frame, "scopeChain").unwrap_or(&Js::Undefined))
            .or_else(|| journal_refusal(cx, at(frame, "journal").unwrap_or(&Js::Undefined))),
        // A run-time arm: its body is code.
        Some("arm") => (!names_code(cx, at(frame, "body"), is_closure)).then(|| NOT_READ.to_string()),
        _ => Some("resume_state_does_not_read".into()),
    })
}

/// A map keyed by the author's names, every entry a descriptor.
fn map_refusal(cx: Cx, entries: Option<&Js>) -> Option<String> {
    pairs(entries).iter().find_map(|(_, entry)| descriptor_refusal(cx, entry))
}

fn value_refusal(cx: Cx, value: &Js) -> Option<String> {
    match text(at(value, "kind")) {
        Some("record") => at(value, "binding").and_then(|x| descriptor_refusal(cx, x)),
        Some("list") => items(at(value, "of")).iter().find_map(|x| value_refusal(cx, x)),
        Some("map") => pairs(at(value, "of")).iter().find_map(|(_, entry)| value_refusal(cx, entry)),
        // Data the engine held, never looked into.
        Some("data" | "file") => None,
        _ => Some("resume_state_does_not_read".into()),
    }
}

/// The first reason this engine does not rebuild one binding descriptor.
/// Every kind is named: a kind added to park_state.ts and not here ends at
/// the last arm, a refusal, never a silent skip.
fn descriptor_refusal(cx: Cx, descriptor: &Js) -> Option<String> {
    let Some(kind) = text(at(descriptor, "kind")) else { return Some("resume_state_does_not_read".into()) };
    match kind {
        "blockMeta" => Some(format!("resume_state_kind:{kind}")),
        "closure" => {
            if !names_code(cx, at(descriptor, "closure"), is_closure) {
                return Some(NOT_READ.into());
            }
            map_refusal(cx, at(descriptor, "captured")).or_else(|| at(descriptor, "scope").and_then(|x| scope_link_refusal(cx, x)))
        }
        "localShape" => (!names_code(cx, at(descriptor, "declaration"), |c| matches!(c, CodeAt::Shape(_)))).then(|| NOT_READ.to_string()),
        "lazyWalk" => Some(LAZY_WALK.into()),
        "handle" => waits_refusal(descriptor).or_else(|| at(descriptor, "old").and_then(|x| descriptor_refusal(cx, x))),
        "sourcePosition" => waits_refusal(descriptor),
        "positions" => items(at(descriptor, "landings")).iter().find_map(|x| descriptor_refusal(cx, x)),
        "tuple" => items(at(descriptor, "slots")).iter().find_map(|x| descriptor_refusal(cx, x)),
        "recordValue" => at(descriptor, "value").and_then(|x| value_refusal(cx, x)),
        "nodePosition" => pairs(at(descriptor, "edges")).iter().find_map(|(_, edge)| match text(at(edge, "kind")) {
            Some("landed") => items(at(edge, "landings")).iter().find_map(|x| descriptor_refusal(cx, x)),
            Some("deferred") => Some(LAZY_WALK.into()),
            _ => Some("resume_state_does_not_read".into()),
        }),
        // Data, a name or an identity: nothing to look into.
        // A name in the file it was declared in: a library has to be one the
        // program links.
        "shape" | "movement" | "fileClosure" => match (cx, text(at(descriptor, "file"))) {
            (Some(checked), Some(path)) if checked.file(&crate::program::DeclaringFile::Library(path.to_string())).is_none() => Some(NOT_READ.into()),
            _ => None,
        },
        "event" | "instance" | "handleRef" | "nodeRef" | "extractRoot" | "extractPosition" | "resource" | "value" | "shapePosition" | "opaque" => None,
        _ => Some("resume_state_does_not_read".into()),
    }
}

/// A record's parked waits, where it has any, read as a park writes them.
fn waits_refusal(descriptor: &Js) -> Option<String> {
    at(descriptor, "waits").is_some_and(|waits| crate::waits::waits_of_js(waits).is_none()).then(|| "resume_state_does_not_read".into())
}

/// Whether a descriptor's code is named as a park names it (`code_ref`) and,
/// given the pinned program, that place holds code of the kind the descriptor
/// needs.
fn names_code(cx: Cx, code: Option<&Js>, wants: fn(&CodeAt) -> bool) -> bool {
    let Some(path) = text(code) else { return false };
    cx.is_none_or(|checked| checked.code(path).is_some_and(|found| wants(&found)))
}

/// Code a closure rides as: a closure, or a movement read as a value.
fn is_closure(code: &CodeAt) -> bool {
    matches!(code, CodeAt::Closure(_) | CodeAt::Movement(_))
}

// ── Suspension ──

impl Run<'_> {
    /// Before a statement (run.ts `interpretBody`): a paused run's flow
    /// suspends where it can, and a `suspendAt` address suspends it, once.
    /// A suspension's work is boxed where a flow suspends: this runs before
    /// every statement and call, and its state is in every body's.
    pub(crate) async fn suspend_before(&self, at: &Address, scope: &Rc<Scope>) -> Result<(), Stop> {
        if self.limit_paused.get() && self.can_suspend() {
            return Err(Box::pin(self.suspend_flow(at, scope)).await?);
        }
        // Nothing to compare, so no text to spell out at every statement: an
        // address is as long as the calls nested above it.
        if self.pending_suspensions.borrow().is_empty() {
            return Ok(());
        }
        let address = at.encode();
        let pending = {
            let mut pending = self.pending_suspensions.borrow_mut();
            pending.iter().position(|a| *a == address).map(|i| pending.remove(i))
        };
        if pending.is_some() {
            return Err(if self.can_suspend() { Box::pin(self.suspend_flow(at, scope)).await? } else { nowhere_to_park(&address) });
        }
        Ok(())
    }

    /// A `suspendAt` address before a statement's k-th call (`… .c k`):
    /// the flow suspends there, once, its statement's finished calls
    /// journalled. Its suspension is boxed, as `suspend_before`'s is.
    pub(crate) async fn suspend_before_call(&self, call_address: &Address, site: &Rc<crate::flow::Site>) -> Result<(), Stop> {
        if self.pending_suspensions.borrow().is_empty() {
            return Ok(());
        }
        let address = call_address.encode();
        let pending = {
            let mut pending = self.pending_suspensions.borrow_mut();
            pending.iter().position(|a| *a == address).map(|i| pending.remove(i))
        };
        if pending.is_some() {
            return Err(if self.serves("park.sink.commitSuspension") && self.in_expression_call.get() == 0 {
                Box::pin(self.suspend_flow(&site.address, &site.scope)).await?
            } else {
                nowhere_to_park(&site.address.encode())
            });
        }
        Ok(())
    }

    /// `suspendAtLimit`: the run met its cost cap in the statement at `at`.
    /// The first time, the run is marked paused and says so; then the flow
    /// suspends just before the statement. What the statement ends with: the
    /// park, or, where the sink cannot suspend, the cap as the run's failure.
    pub(crate) async fn suspend_at_limit(&self, cap: CapExceeded, at: &Address, scope: &Rc<Scope>) -> Stop {
        match self.pause_at_limit(cap, at, scope).await {
            Ok(stop) | Err(stop) => stop,
        }
    }

    async fn pause_at_limit(&self, cap: CapExceeded, at: &Address, scope: &Rc<Scope>) -> Result<Stop, Stop> {
        if !self.can_suspend() {
            return Ok(Stop::Thrown(Failure::CapExceeded(cap)));
        }
        if !self.limit_paused.get() {
            // A sink that can suspend but keeps no pause is skipped, as
            // `commitLimitPause?.` skips it.
            if self.serves("park.sink.commitLimitPause") {
                self.ask(host::park::commit_limit_pause(self.segment(), &cap)).await.map_err(Stop::Thrown)?;
            }
            self.limit_paused.set(true);
            self.trace(TraceEntry::Warning { code: "RUN_PAUSED_COST_CAP".into(), message: Some(cap.paused_message()) });
        }
        self.suspend_flow(at, scope).await
    }

    /// run.ts `canSuspend`: the host's park sink commits suspensions. A
    /// body a walk's WHERE or ORDER BY runs has no statement to come back
    /// to, so a cost cap met there is carried out to the walk's statement,
    /// which suspends.
    fn can_suspend(&self) -> bool {
        !self.call_sites.borrow().is_empty() && self.serves("park.sink.commitSuspension") && self.in_expression_call.get() == 0
    }

    /// `suspendFlow`: the suspended state committed and the flow parked at
    /// `at`. Asked only where the sink can suspend.
    async fn suspend_flow(&self, at: &Address, scope: &Rc<Scope>) -> Result<Stop, Stop> {
        let address = at.encode();
        let state = suspended_state(self, &address, scope).await.map_err(Stop::Thrown)?;
        let request = host::park::commit_suspension(self.segment(), &address, self.encode(&state).map_err(Stop::Thrown)?);
        self.ask(request).await.map_err(Stop::Thrown)?;
        self.trace_park();
        Ok(Stop::Parked(address))
    }
}

fn nowhere_to_park(address: &str) -> Stop {
    Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("the run was asked to suspend at '{address}' and has nowhere durable to park")))
}

// ── Reading a stored state (a JavaScript value, in its stored key order) ──

/// `value[key]`, absent for `undefined` as a stored key's absence reads.
pub(crate) fn at<'v>(value: &'v Js, key: &str) -> Option<&'v Js> {
    match value {
        Js::Object(object) => object.get(key).filter(|v| !matches!(v, Js::Undefined)),
        _ => None,
    }
}

pub(crate) fn text(value: Option<&Js>) -> Option<&str> {
    match value {
        Some(Js::String(s)) => Some(s.as_str()),
        _ => None,
    }
}

pub(crate) fn items(value: Option<&Js>) -> Vec<Js> {
    match value {
        Some(Js::Array(list)) => list.items().clone(),
        _ => Vec::new(),
    }
}

pub(crate) fn pairs(value: Option<&Js>) -> &[(String, Js)] {
    match value {
        Some(Js::Object(object)) => object.entries(),
        _ => &[],
    }
}

pub(crate) fn id_of(value: Option<&Js>) -> Option<u64> {
    match value {
        Some(Js::Number(n)) if *n >= 0.0 && n.fract() == 0.0 => Some(*n as u64),
        _ => None,
    }
}

/// The reading side of one park's tables (`ParkReader`): each number is
/// the one node, or the one write handle, every reference to it rehydrates
/// to.
#[derive(Default)]
pub(crate) struct ParkReader {
    nodes: RefCell<Vec<(u64, Rc<RefCell<Node>>)>>,
    unfilled: RefCell<Vec<u64>>,
    /// Every numbered descriptor the WHOLE parked state carries, by its
    /// number, indexed before anything is read (`handleDescriptors`,
    /// `nodeDescriptors`): a reference is resolved from it whichever copy of
    /// a scope (or frame, or journal) the reader walks, and in whatever order
    /// the state's keys come back. The writer numbers a handle or node at its
    /// FIRST sighting in its own walk order, which need not be a place the
    /// reader walks at all.
    handle_descriptors: Vec<(u64, Js)>,
    node_descriptors: Vec<(u64, Js)>,
    handles: RefCell<Vec<(u64, Rc<Handle>)>>,
    unfilled_handles: RefCell<Vec<u64>>,
    /// Every numbered scope's written copy anywhere in the state — a chain's,
    /// or a closure's `scope` — first wins (`scopeDescriptors`).
    scope_descriptors: Vec<(u64, Js)>,
    /// Each numbered scope as the ONE scope every closure naming it holds
    /// (`scopes`): the live scope a resume read a chain copy into, or one
    /// built from the scope's written copy.
    scopes: RefCell<Vec<(u64, Rc<Scope>)>>,
    /// The state says every held name was typed (`heldTypes`): one it
    /// saved with no `declared` needed none.
    held_types: bool,
    /// What is read came from another run, on a text that need not be this
    /// one's: nothing it says of declarations is read.
    foreign: bool,
}

impl ParkReader {
    /// A reader of the park `state` was written as — a whole parked state
    /// (`newParkReader(state)`).
    pub(crate) fn over_state(state: &Js) -> ParkReader {
        let mut park = ParkReader { held_types: matches!(at(state, "heldTypes"), Some(Js::Number(n)) if *n == 1.0), ..ParkReader::default() };
        index_state(state, &mut park);
        park
    }

    /// A reader of one descriptor stored on its own (`newParkReaderOf`).
    pub(crate) fn over_descriptor(descriptor: &Js) -> ParkReader {
        let mut park = ParkReader::default();
        index_descriptor(descriptor, &mut park);
        park
    }

    /// A reader of a descriptor another run wrote (a fire's argument).
    pub(crate) fn over_foreign_descriptor(descriptor: &Js) -> ParkReader {
        ParkReader { foreign: true, ..ParkReader::over_descriptor(descriptor) }
    }

    /// What a held name's descriptor says of where it was declared. A park
    /// that typed every held name saved one with no `declared` only when it
    /// needed none (the return slot, a file's own name of a kind a resume
    /// makes again). The reader cannot tell those cases apart, so it reads
    /// any such name as made again; a `declared` that does not read says
    /// nothing.
    pub(crate) fn held_of(&self, descriptor: &Js) -> Held {
        if self.foreign {
            return Held::Unknown;
        }
        match at(descriptor, "declared") {
            Some(_) => declared_of(descriptor).into(),
            None if self.held_types => Held::MadeAgain,
            None => Held::Unknown,
        }
    }

    pub(crate) fn node(&self, id: u64) -> Option<Rc<RefCell<Node>>> {
        self.nodes.borrow().iter().find(|(i, _)| *i == id).map(|(_, n)| n.clone())
    }

    pub(crate) fn node_descriptor(&self, id: u64) -> Option<Js> {
        self.node_descriptors.iter().find(|(i, _)| *i == id).map(|(_, d)| d.clone())
    }

    pub(crate) fn node_unfilled(&self, id: u64) -> bool {
        self.unfilled.borrow().contains(&id)
    }

    pub(crate) fn handle_unfilled(&self, id: u64) -> bool {
        self.unfilled_handles.borrow().contains(&id)
    }

    pub(crate) fn handle(&self, id: u64) -> Option<Rc<Handle>> {
        self.handles.borrow().iter().find(|(i, _)| *i == id).map(|(_, h)| h.clone())
    }

    pub(crate) fn handle_descriptor(&self, id: u64) -> Option<Js> {
        self.handle_descriptors.iter().find(|(i, _)| *i == id).map(|(_, d)| d.clone())
    }

    /// Made, and its own descriptor not read yet.
    pub(crate) fn handle_registered(&self, id: u64, handle: Rc<Handle>) {
        self.handles.borrow_mut().push((id, handle));
        self.unfilled_handles.borrow_mut().push(id);
    }

    pub(crate) fn handle_filled(&self, id: u64) {
        self.unfilled_handles.borrow_mut().retain(|i| *i != id);
    }

    /// `assertParkRead`: every number a reference named was read, a node's
    /// or a handle's; a resume that went on would read an empty stand-in
    /// where the run had something.
    pub(crate) fn assert_read(&self) -> Result<(), String> {
        if let Some(id) = self.unfilled() {
            return Err(format!("the parked state refers to run-built node(s) #{id} that it never wrote"));
        }
        if let Some(id) = self.unfilled_handles.borrow().first() {
            return Err(format!("the parked state refers to write handle(s) #{id} that it never wrote"));
        }
        Ok(())
    }

    pub(crate) fn numbered(&self, id: u64) -> Rc<RefCell<Node>> {
        if let Some((_, node)) = self.nodes.borrow().iter().find(|(i, _)| *i == id) {
            return node.clone();
        }
        let node = Rc::new(RefCell::new(Node::default()));
        self.nodes.borrow_mut().push((id, node.clone()));
        self.unfilled.borrow_mut().push(id);
        node
    }

    /// The scope numbered `id`, once the resume has it.
    pub(crate) fn scope(&self, id: u64) -> Option<Rc<Scope>> {
        self.scopes.borrow().iter().find(|(i, _)| *i == id).map(|(_, s)| s.clone())
    }

    /// The written copy of the scope numbered `id`, wherever it is.
    pub(crate) fn scope_descriptor(&self, id: u64) -> Option<Js> {
        self.scope_descriptors.iter().find(|(i, _)| *i == id).map(|(_, d)| d.clone())
    }

    /// `scopes.set`: the scope every closure naming `id` holds.
    pub(crate) fn scope_registered(&self, id: u64, scope: Rc<Scope>) {
        self.scopes.borrow_mut().push((id, scope));
    }

    /// `registerLiveScope`: a chain copy the resume read into `scope`, live —
    /// when it is numbered, the scope every closure naming that number holds.
    pub(crate) fn register_live_scope(&self, copy: &Js, scope: &Rc<Scope>) {
        if let Some(id) = id_of(at(copy, "id"))
            && self.scope(id).is_none()
        {
            self.scope_registered(id, scope.clone());
        }
    }

    pub(crate) fn filled(&self, id: u64) {
        self.unfilled.borrow_mut().retain(|i| *i != id);
    }

    pub(crate) fn unfilled(&self) -> Option<u64> {
        self.unfilled.borrow().first().copied()
    }
}

/*
 * The index follows each descriptor's STRUCTURE, the shapes the reader reads
 * (serialize.ts `indexState` / `indexDescriptor`) — never a list of key
 * names. A scope's `bindings`, a closure's `captured` and an edge map are
 * keyed by the AUTHOR's names, so they are walked as maps of descriptors
 * whatever the names are; a code-tree member (a closure's body, a walk's
 * head, an arm's body) is skipped only on the descriptor that has it, by not
 * being a member the walk visits.
 */

/// Every numbered handle and node descriptor anywhere in a parked state: its
/// scopes, frames and journals.
fn index_state(state: &Js, park: &mut ParkReader) {
    index_scopes(at(state, "scopeChain"), park);
    index_journal(at(state, "journal"), park);
    for frame in &items(at(state, "frames")) {
        // A run-time arm's `body` is code; its bindings ride on the chain.
        if let Some("call" | "member") = text(at(frame, "kind")) {
            index_scopes(at(frame, "scopeChain"), park);
            index_journal(at(frame, "journal"), park);
        }
    }
}

fn index_scopes(chain: Option<&Js>, park: &mut ParkReader) {
    for scope in &items(chain) {
        if let Some(id) = id_of(at(scope, "id")) {
            index_scope_copy(id, scope, park);
        }
        if let Some(parent) = at(scope, "parent") {
            index_scope_link(parent, park);
        }
        index_map(at(scope, "bindings"), park);
    }
}

fn index_scope_copy(id: u64, copy: &Js, park: &mut ParkReader) {
    if !park.scope_descriptors.iter().any(|(i, _)| *i == id) {
        park.scope_descriptors.push((id, copy.clone()));
    }
}

/// A scope link (`ScopeLink`): a written `scope`'s bindings are a map of
/// descriptors, and its parent a link; a `scopeRef` or a `file` holds
/// nothing.
fn index_scope_link(link: &Js, park: &mut ParkReader) {
    match text(at(link, "kind")) {
        Some("scope") => {
            if let Some(id) = id_of(at(link, "id")) {
                index_scope_copy(id, link, park);
            }
            if let Some(parent) = at(link, "parent") {
                index_scope_link(parent, park);
            }
            index_map(at(link, "bindings"), park);
        }
        Some("scopeRef" | "file") => {}
        other => unreachable_kind("scope link", other),
    }
}

fn index_journal(journal: Option<&Js>, park: &mut ParkReader) {
    for event in &items(journal) {
        match at(event, "value") {
            None | Some(Js::Null) | Some(Js::Undefined) => {}
            Some(value) => index_descriptor(value, park),
        }
    }
}

/// A map keyed by the author's names, every entry a descriptor.
fn index_map(entries: Option<&Js>, park: &mut ParkReader) {
    for (_, entry) in pairs(entries) {
        index_descriptor(entry, park);
    }
}

fn index_value(value: &Js, park: &mut ParkReader) {
    match text(at(value, "kind")) {
        Some("record") => {
            if let Some(binding) = at(value, "binding") {
                index_descriptor(binding, park);
            }
        }
        Some("list") => items(at(value, "of")).iter().for_each(|entry| index_value(entry, park)),
        Some("map") => pairs(at(value, "of")).iter().for_each(|(_, entry)| index_value(entry, park)),
        // `data` and `file`: data the engine held, numbering nothing.
        Some("data" | "file") => {}
        // resume_refusal has refused any other kind before a reader indexes.
        other => unreachable_kind("value", other),
    }
}

/// A kind the admission check refused is never indexed; one that reaches
/// here is a kind added without a decision, and fails loudly.
fn unreachable_kind(what: &str, kind: Option<&str>) {
    panic!("park reader: {what} kind {kind:?} is not one this engine reads");
}

fn index_descriptor(descriptor: &Js, park: &mut ParkReader) {
    match text(at(descriptor, "kind")) {
        Some("handle") => {
            if let Some(id) = id_of(at(descriptor, "id"))
                && !park.handle_descriptors.iter().any(|(i, _)| *i == id)
            {
                park.handle_descriptors.push((id, descriptor.clone()));
            }
            if let Some(old) = at(descriptor, "old") {
                index_descriptor(old, park);
            }
        }
        Some("nodePosition") => {
            if let Some(id) = id_of(at(descriptor, "id"))
                && !park.node_descriptors.iter().any(|(i, _)| *i == id)
            {
                park.node_descriptors.push((id, descriptor.clone()));
            }
            for (_, edge) in pairs(at(descriptor, "edges")) {
                match text(at(edge, "kind")) {
                    Some("landed") => items(at(edge, "landings")).iter().for_each(|landing| index_descriptor(landing, park)),
                    other => unreachable_kind("edge", other),
                }
            }
        }
        Some("blockMeta") => {
            for (_, landings) in pairs(at(descriptor, "edges")) {
                items(Some(landings)).iter().for_each(|landing| index_descriptor(landing, park));
            }
        }
        Some("positions") => items(at(descriptor, "landings")).iter().for_each(|landing| index_descriptor(landing, park)),
        Some("tuple") => items(at(descriptor, "slots")).iter().for_each(|slot| index_descriptor(slot, park)),
        // A closure's `closure` is code; its capture is a map of descriptors,
        // and its scope a scope link.
        Some("closure") => {
            index_map(at(descriptor, "captured"), park);
            if let Some(link) = at(descriptor, "scope") {
                index_scope_link(link, park);
            }
        }
        Some("recordValue") => {
            if let Some(value) = at(descriptor, "value") {
                index_value(value, park);
            }
        }
        // Nothing a park numbers: their payload is data or code, never a
        // descriptor.
        Some(
            "event" | "instance" | "handleRef" | "nodeRef" | "extractRoot" | "extractPosition" | "sourcePosition" | "resource" | "value"
            | "shape" | "localShape" | "movement" | "fileClosure" | "shapePosition" | "opaque",
        ) => {}
        other => unreachable_kind("descriptor", other),
    }
}

/// `parseAddress` for the steps this engine runs (`s`, `b`).
pub(crate) fn parse_address(text: &str) -> Option<Vec<(char, usize)>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    text.split('.')
        .map(|step| {
            let mut chars = step.chars();
            let kind = chars.next()?;
            let index = chars.as_str().parse().ok()?;
            matches!(kind, 's' | 'b' | 'i' | 'c').then_some((kind, index))
        })
        .collect()
}

/// `durationToMs`: unit-suffixed parts (`1h30m`), `None` for a text that is
/// not one.
pub fn duration_ms(raw: &str) -> Option<f64> {
    let mut total = 0.0;
    let mut digits = String::new();
    let mut any = false;
    for c in raw.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        let unit = match c {
            's' => 1_000.0,
            'm' => 60_000.0,
            'h' => 3_600_000.0,
            'd' => 86_400_000.0,
            'w' => 604_800_000.0,
            _ => return None,
        };
        if digits.is_empty() {
            return None;
        }
        total += digits.parse::<f64>().ok()? * unit;
        digits.clear();
        any = true;
    }
    (any && digits.is_empty()).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The held declarations are read by the state's structure: a scope's
    /// names, a held closure's capture and the scope it holds, a frame's
    /// chain; never a value's data, whatever keys it carries.
    #[test]
    fn held_declarations_are_read_from_scopes_and_captures_never_from_data() {
        let declared = |at: [u32; 2], written: Json| serde_json::json!({ "at": at, "type": written });
        let number = serde_json::json!({ "field": "number" });
        let data = serde_json::json!({ "bindings": { "x": { "kind": "value", "value": 1, "declared": declared([9, 9], number.clone()) } } });
        let state = serde_json::json!({
            "version": 4,
            "address": "s1",
            "bindingName": null,
            "scopeChain": [
                { "bindings": { "n": { "kind": "value", "value": 1, "declared": declared([4, 3], number.clone()) }, "d": { "kind": "value", "value": data, "declared": { "at": [5, 3] } } } },
            ],
            "frames": [{ "kind": "call", "index": 0, "next": 1, "callee": "f", "journal": [], "scopeChain": [
                { "bindings": { "g": { "kind": "closure", "closure": "/statements/0/body/0/value/closure", "captured": {}, "scope": { "kind": "scope", "id": 0, "parent": { "kind": "file" }, "bindings": {
                    "k": { "kind": "value", "value": 2, "declared": { "file": "lib/x", "at": [2, 16], "type": { "live": true } } },
                } } } } },
            ] }],
            "heldTypes": 1,
        });
        let wire = crate::env::encode_plain(&crate::env::js_of_json(&state));
        let held = held_declarations(&wire);
        let keys: Vec<(Option<&str>, (u32, u32), &str, Option<&Json>)> = held.iter().map(|h| (h.file.as_deref(), h.at, h.name.as_str(), h.written.as_ref())).collect();
        let live = serde_json::json!({ "live": true });
        assert_eq!(keys, vec![(None, (5, 3), "d", None), (None, (4, 3), "n", Some(&number)), (Some("lib/x"), (2, 16), "k", Some(&live))]);
    }

    /// The return slot needs no declaration only where the check lists the
    /// program's declarations and none is spelled as the slot. A check
    /// answer that lists none (a host's, with no `bindings` member) cannot
    /// say so: the slot is unknown, and the park withholds the marker.
    #[test]
    fn the_return_slot_withholds_the_marker_when_the_answer_lists_no_bindings() {
        crate::run::with_bare_run("function m(n: <number>) {\n  x = 1\n}", |run| {
            let descriptor = || object_of(vec![("kind", Js::str("value")), ("value", Js::Number(1.0))]);
            let mut park = ParkWriter::default();
            assert!(run.checked.bindings.is_none(), "the bare run's answer lists no bindings");
            with_declared(run, crate::run::RETURN_SLOT, descriptor(), &Held::Unknown, &mut park);
            assert_eq!(park.undeclared, vec![crate::run::RETURN_SLOT.to_string()]);
            run.checked.bindings = Some(Default::default());
            let mut park = ParkWriter::default();
            with_declared(run, crate::run::RETURN_SLOT, descriptor(), &Held::Unknown, &mut park);
            assert_eq!(park.undeclared, Vec::<String>::new(), "where the answer lists them, none spells the slot");
        });
    }

    #[test]
    fn durations_read_as_duration_to_ms_reads_them() {
        assert_eq!(duration_ms("30s"), Some(30_000.0));
        assert_eq!(duration_ms("1h30m"), Some(5_400_000.0));
        assert_eq!(duration_ms("2d"), Some(172_800_000.0));
        assert_eq!(duration_ms("h"), None);
        assert_eq!(duration_ms("30"), None);
    }

    /// A record a pick bound parks as serialize.ts writes a source
    /// position: the position, and the graph it was read from by name.
    #[test]
    fn a_picked_record_parks_as_the_typescript_writes_it() {
        crate::run::with_bare_run("function m(msg: <inbox-[:message]->>) {\n  x = 1\n}", |run| {
            let read = Rc::new(crate::traverse::Read {
                instance: crate::host::Instance { id: "i1".into(), methods: Rc::new(Vec::new()) },
                adapter_type: "graph".into(),
                graph: Rc::new(InstanceBinding { name: "kg".into(), adapter_slug: "kg".into(), credential_name: None, construction_config: Vec::new(), schema: None }),
                start_surface_type: None,
                incoming: false,
                edge_properties: false,
                streams: false,
                raw: false,
            });
            let scope = Scope::root();
            scope.declare("c", Binding::Landed(Rc::new(crate::bindings::Landed::new(Js::Undefined, None, read))));
            // A host that serves no source store is asked nothing: the writers
            // are ready at once.
            fn ready<T>(future: impl std::future::Future<Output = T>) -> T {
                let mut future = std::pin::pin!(future);
                match future.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
                    std::task::Poll::Ready(value) => value,
                    std::task::Poll::Pending => panic!("a park asked its host"),
                }
            }
            for state in [ready(parked_state(run, "s0", None, &scope)), ready(suspended_state(run, "s0", &scope))] {
                let state = crate::env::encode_plain(&state.expect("a picked record parks"));
                let text = state.to_string();
                assert!(text.contains(r#"[["kind","sourcePosition"],["read",["o",[["instanceName","kg"],["instance",["o",[["name","kg"],["adapterSlug","kg"]]]]]]]"#), "{text}");
            }
        });
    }

    #[test]
    fn addresses_parse_back() {
        assert_eq!(parse_address("s1.b0.s2"), Some(vec![('s', 1), ('b', 0), ('s', 2)]));
        assert_eq!(parse_address("s1.x0"), None);
    }

}
