//! Typing one expression against a scope (`ExpressionTyping` in
//! checker/typing.ts): `infer` and `infer_exact`, the walk of a traversal's
//! steps, narrowing by the presence a condition proves, and what a choice
//! may hold (`may_hold_type`).
//!
//! The core types; the families judge. Each family that has rules about an
//! expression is called at a fixed point (`crate::families::<family>::…`)
//! with the operand types in hand, and reports through `Typing::report`.
//! A family hook never changes the type the core answers.

use std::rc::Rc;
use std::collections::HashMap;

use indexmap::IndexMap;
use movement_parser::ast::Span;
use movement_parser::surface::phrase::spell_word;
use movement_parser::catalog::types::EdgeSchema;
use movement_parser::lowering::expression::{
    AggregationFunction, EdgeStep, Expression, FilterOperator, ListElement, LogicalOp, ObjectMember, StaticValue, TraversalStep,
};

use crate::codes;
use crate::families::walks::{FieldRead, HeldRead};
use crate::diagnostic::{Diagnostic, Severity};

use super::field::*;
use super::narrowing::{PresenceProof, condition_proofs, exists_subject, is_position_terminal, negative_condition_proofs};
use super::unions::{join_field_types, join_positions, joined_arms, joined_under, one_record_of};
use super::pinned_member::selected_member;
use super::union_walk::{MemberOnly, Subject, member_only};
use super::position::{EdgeLanding, Position, describe_position, edge_landing, edge_landing_describing, position_ref_in, refine_selected, unselected_members, instance_of_ref, lookup_property_type, narrow_present, narrow_present_node, narrow_present_path};
use super::stdlib::{answer_may_be_absent, bare_coercer_returns, movement_meta_key_type, stdlib_function_by_id};

/// What the typing asks of the scope it types in (the TypeScript's
/// `ExpressionTyping` options).
pub trait TypeEnv {
    /// A name bound on the arrow plane: an instance, a record, a closure.
    fn resolve_root(&self, name: &str) -> Option<Position>;
    /// A name bound on the dot plane: a value.
    fn resolve_scalar(&self, name: &str) -> Option<Ty>;
    /// A movement parameter typed against an event the catalog does not
    /// describe (`undescribedEventOf`); its `resolve_root` is `None`.
    fn undescribed_event(&self, _name: &str) -> Option<crate::families::walks::UndescribedEvent> {
        None
    }
    /// What a name bound to a choice may hold where its type cannot say.
    fn resolve_may_hold(&self, _name: &str) -> Option<Ty> {
        None
    }
    /// The records a name was declared as, before any test narrowed it.
    fn resolve_unnarrowed_root(&self, _name: &str) -> Option<Position> {
        None
    }
    fn name_in_scope(&self, _name: &str) -> bool {
        false
    }
    /// A name bound to a value whose own typing reported an error, so it
    /// has no type (`SymbolTypes::refused`).
    fn is_refused_name(&self, _name: &str) -> bool {
        false
    }
    /// The plugin a call names here (`team.isMember`, as the program
    /// imports it), as its catalog declares it.
    fn plugin(&self, _name: &str) -> Option<movement_parser::catalog::types::PluginSpec> {
        None
    }
    /// Whether a call of `name` runs a function the program declares.
    fn declares_function(&self, _name: &str) -> bool {
        false
    }
    /// The function a call of `name` runs, as its signature says, where the
    /// check took the call in a walk's WHERE or ORDER BY and typed the
    /// function before this typing.
    fn declared_function(&self, _name: &str) -> Option<super::position::ClosureType> {
        None
    }
    /// The variables in scope, innermost first: what a bare name in a hop's
    /// WHERE may have meant (the did-you-mean).
    fn value_names_in_scope(&self) -> Vec<String> {
        Vec::new()
    }
    /// A name known to hold a record nobody can name.
    fn is_record_name(&self, _name: &str) -> bool {
        false
    }
    /// A name bound to a block over a walk: its records, in this order.
    fn plural_order_of(&self, _name: &str) -> Option<CollectionOrder> {
        None
    }
    /// `isDeclaredGraphToken`: the instance is a declared shape's own graph
    /// (its records' fields are the program's words), not a system's.
    fn is_declared_graph(&self, _instance: &super::position::InstanceRef) -> bool {
        false
    }
    /// `upgradingFrom`: the release a check for a move up starts from.
    fn upgrading_from(&self) -> Option<&str> {
        None
    }
    /// Whether the host's zone database knows `zone`; `None` for a typing
    /// with no host behind it (one outside a check), which accuses nothing.
    fn is_zone(&self, _zone: &str) -> Option<bool> {
        None
    }
    /// What `proof` proves about the other hoisted reads of the entry it is
    /// about (`EntryRead`).
    fn same_entry(&self, _proof: &PresenceProof) -> Vec<PresenceProof> {
        Vec::new()
    }
    /// The index read a hoisted name stands for, as written (`l[1]`).
    fn entry_read_text(&self, _name: &str) -> Option<String> {
        None
    }
    /// The binding a name read here resolves to: two reads through one
    /// binding are about one value, however far apart they are written.
    fn binding_of(&self, _name: &str) -> Option<crate::scope::SymbolId> {
        None
    }
}

/// An environment with nothing in it.
pub struct EmptyEnv;

impl TypeEnv for EmptyEnv {
    fn resolve_root(&self, _name: &str) -> Option<Position> {
        None
    }
    fn resolve_scalar(&self, _name: &str) -> Option<Ty> {
        None
    }
}

/// How a map's member is read (`read_dict_member`): inside a map already
/// read, and through it with `?.`.
#[derive(Clone, Copy)]
struct DictRead {
    within: bool,
    optional: bool,
}

/// The identity of an expression node, for the per-node answers kept while
/// typing (the TypeScript's `WeakMap`s). Never dereferenced.
/// The hops a traversal walks: its own steps, or the ones an `exists(…)`
/// carries when the traversal has none.
fn walk_hops<'a>(steps: &'a [TraversalStep], expression: &'a Expression) -> &'a [TraversalStep] {
    match expression {
        Expression::Exists { steps: inside, .. } if steps.is_empty() => inside,
        _ => steps,
    }
}

/// The field a read off a value names first (`Stage` in `.Stage` and in
/// `.Stage.x`); `None` for a walk, a presence test or the record itself.
fn field_read_name(expr: &Expression) -> Option<&str> {
    match expr {
        Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. }
            if property_type_id != super::narrowing::POSITION_SENTINEL =>
        {
            Some(property_type_id)
        }
        Expression::Traverse { alias_root: Some(head), steps, expression, .. } if steps.is_empty() && !matches!(**expression, Expression::Exists { .. }) => Some(head),
        _ => None,
    }
}

/// The field a walk reads off where it lands (`m-[:E]->.Title`), not a read
/// on past it.
pub(crate) fn walked_field(expr: &Expression) -> Option<&str> {
    match expr {
        Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. }
            if property_type_id != super::narrowing::POSITION_SENTINEL =>
        {
            Some(property_type_id)
        }
        _ => None,
    }
}

/// How many records one hop holds off the record it starts at: what its
/// edge declares, forward. A hop backwards, along an edge that lands on
/// one of several types, off a connection, a program's own node or a handle
/// whose type the catalog does not describe, or one the checker cannot type
/// holds many. A WHERE (or a LIMIT) in the brackets of an edge that holds
/// exactly one may leave none.
fn hop_holds(from: Option<&Position>, edge: &EdgeStep, schema: Option<&EdgeSchema>, landing: Option<&Position>) -> WalkHolds {
    use movement_parser::catalog::types::EdgeHolds;
    use movement_parser::lowering::expression::EdgeDirection;
    let a_record = match from {
        Some(Position::Position(_)) => true,
        Some(handle @ Position::Handle(_)) => super::position::position_schema_of_ref(handle).is_some(),
        _ => false,
    };
    let forward_off_a_record = edge.direction == EdgeDirection::Outgoing && a_record;
    let one_landing = !matches!(landing, None | Some(Position::OneOf(_))) && schema.is_some_and(|s| s.polymorphic != Some(true));
    let (true, true, Some(declared)) = (forward_off_a_record, one_landing, schema.and_then(|s| s.holds)) else { return WalkHolds::Many };
    let narrowed = edge.expression_filter.is_some() || edge.cardinality.as_ref().is_some_and(|c| c.limit.is_some());
    match declared {
        EdgeHolds::One if !narrowed => WalkHolds::One,
        EdgeHolds::One | EdgeHolds::OneOrZero => WalkHolds::OneOrZero,
    }
}

/// A walk as it is written, where every hop is a plain edge with nothing in
/// its brackets but an alias: `m-[:Home]->`.
fn walk_spelling(root: Option<&str>, steps: &[TraversalStep]) -> Option<String> {
    let mut spelled = crate::families::names::spell_name(root?);
    for step in steps {
        let TraversalStep::Edge(edge) = step else { return None };
        if edge.expression_filter.is_some() || edge.cardinality.is_some() || edge.direction != movement_parser::lowering::expression::EdgeDirection::Outgoing {
            return None;
        }
        let alias = edge.alias.as_deref().map(crate::families::names::spell_name).unwrap_or_default();
        // An engine-made edge (`@old`) is written bare, as the parser reads it.
        let named = if super::position::is_artificial_edge(&edge.edge_type_id) { edge.edge_type_id.clone() } else { crate::families::names::spell_name(&edge.edge_type_id) };
        spelled.push_str(&format!("-[{alias}:{named}]->"));
    }
    Some(spelled)
}

/// A record value, or a union of them, once the key path `path` off it is
/// proved present: each member's key along the path is present, and a
/// member that lacks one is dropped, since a read off it would be absent
/// (TypeScript's `in`). `None` when there is nothing to narrow.
pub fn dict_with_path_present(held: &Ty, path: &[String]) -> Option<Ty> {
    // A key that is there is read off a record that is there, so the proof
    // makes a holder that may be absent present (`x?.b != null`), as it
    // does a held record.
    let present = strip_absent(held);
    match path_present(present, path) {
        PathPresent::Narrowed(narrowed) => Some(narrowed),
        PathPresent::Kept if is_maybe_absent(Some(held)) && dict_members(present).is_some() => Some(present.clone()),
        PathPresent::Kept | PathPresent::Dropped => None,
    }
}

enum PathPresent {
    Kept,
    /// No member can hold the path.
    Dropped,
    Narrowed(Ty),
}

fn path_present(held: &Ty, path: &[String]) -> PathPresent {
    let Some((key, rest)) = path.split_first() else { return PathPresent::Kept };
    let members: &[Ty] = match held {
        Ty::Union(members) => members,
        Ty::Dict { .. } => std::slice::from_ref(held),
        _ => return PathPresent::Kept,
    };
    if !members.iter().all(|member| matches!(member, Ty::Dict { .. })) {
        return PathPresent::Kept;
    }
    let mut changed = false;
    let mut kept = Vec::new();
    for member in members {
        match member_with_path_present(member, key, rest) {
            PathPresent::Kept => kept.push(member.clone()),
            PathPresent::Dropped => changed = true,
            PathPresent::Narrowed(narrowed) => {
                changed = true;
                kept.push(narrowed);
            }
        }
    }
    match value_union(&kept) {
        None => PathPresent::Dropped,
        Some(narrowed) if changed => PathPresent::Narrowed(narrowed),
        Some(_) => PathPresent::Kept,
    }
}

fn member_with_path_present(member: &Ty, key: &str, rest: &[String]) -> PathPresent {
    let Ty::Dict { of, shape: Some(shape) } = member else { return PathPresent::Kept };
    let Some(slot) = shape.get(key) else { return PathPresent::Dropped };
    let Some(slot) = slot.as_ref() else { return PathPresent::Kept };
    let present = strip_absent(slot);
    let narrowed = match path_present(present, rest) {
        PathPresent::Dropped => return PathPresent::Dropped,
        PathPresent::Kept if !is_maybe_absent(Some(slot)) => return PathPresent::Kept,
        PathPresent::Kept => present.clone(),
        PathPresent::Narrowed(narrowed) => narrowed,
    };
    let mut shape = shape.clone();
    Rc::make_mut(&mut shape).insert(key.to_string(), Some(narrowed));
    PathPresent::Narrowed(Ty::Dict { of: of.clone(), shape: Some(shape) })
}

fn key(expr: &Expression) -> usize {
    expr as *const Expression as usize
}

/// The hop whose WHERE is being typed.
pub struct HopWhere {
    pub alias: Option<String>,
}

pub struct Typing<'a> {
    pub env: &'a dyn TypeEnv,
    /// Where diagnostics point (one expression slot).
    pub span: Span,
    /// Hop aliases bound by the walks typed so far.
    pub locals: IndexMap<String, Option<Position>>,
    /// The walk being typed is awaited (`await x-[:E]->`).
    pub awaited: bool,
    /// The walk being typed is an address that types what lands (a declared
    /// edge's `<crm-[:Company]->>`): nothing is traversed, so what a
    /// traversal must not do is not asked of it.
    pub address: bool,
    /// The walk is being described, not read (`Analysis::type_walk`): it
    /// follows any edge, and what a read must not do is not asked of it. Never
    /// set by a program's check.
    pub(crate) describing: bool,
    /// The name a walk starts at, while its first edge is stepped (`msg` in
    /// `msg-[:Interactions]->`): set by whoever knows it, before `walk_steps`.
    /// Likewise the name a read is taken off (`msg` in `msg.Subject`).
    pub step_root: Option<String>,
    pub last_edge_schema: Option<EdgeSchema>,
    pub last_landings: Vec<Option<Position>>,
    pub last_ordering: CollectionOrder,
    pub last_ordering_edge: Option<String>,
    /// How many records the last walk's hops hold off its start.
    pub last_holds: WalkHolds,
    pub diagnostics: Vec<Diagnostic>,
    /// Edges read bare that their source would announce (`onWatchableRead`):
    /// whoever polls decides whether that is worth saying.
    pub watchable_reads: Vec<String>,
    /// The field a write puts this value into (`WriteTargetRef`): its type,
    /// and its borrowable spelling (`crm.companies.stage`) when known.
    pub write_target: Option<(Ty, Option<String>)>,
    /// Each bare name read in a hop's WHERE or ORDER BY that
    /// no variable in scope binds: true while every hop it was read in is
    /// known not to carry it (reported here as an unknown name, so the
    /// spelling rule that would offer the hop's alias leaves it alone).
    pub bare_walk_names: IndexMap<String, bool>,
    /// While a hop's WHERE is typed: that hop's alias, if it has one. The
    /// WHERE reads the hop's record bare (`Previous`) and through the alias
    /// (`c.Previous.Stage`), so a field proved present one way is present
    /// the other.
    pub hop_where: Option<HopWhere>,
    /// The hops of the walk being typed that nothing fetches, by their place
    /// in it (a listen's hops judged on each arrival): what fetching them
    /// would cost is not said of them.
    pub unfetched_hops: Vec<usize>,
    narrowed_scalars: HashMap<String, Ty>,
    narrowed_roots: HashMap<String, Position>,
    read_types: HashMap<usize, Option<Ty>>,
    exact_types: HashMap<usize, Option<Ty>>,
    bare_names: HashMap<usize, String>,
    /// The literals the field being read is compared with, while the left side
    /// of a comparison against literals is typed: a read of a field whose
    /// meaning changed is not warned when the literals are values it says did
    /// not change (`ChangedField::unchanged_values`).
    pub(crate) compared_with: Option<Vec<String>>,
    /// Each traversal's own walk: its order and last edge (`walkOrderings`).
    walk_orderings: HashMap<usize, (CollectionOrder, Option<String>)>,
    /// How many records each traversal holds.
    walk_holds: HashMap<usize, WalkHolds>,
    /// Where each traversal landed (`walkDestinations`).
    walk_destinations: HashMap<usize, Position>,
    /// Expressions a closure operand was refused in (`closureOperandRefused`),
    /// so a list or map holding one does not say so again.
    closure_operand_refused: std::collections::HashSet<usize>,
    /// For the story analysis (crate::story): each walk typed inside the
    /// expression, and whether it calls a model or reads the clock. `None`,
    /// and nothing kept, unless a story is being recorded.
    pub observed: Option<Box<crate::story::Observed>>,
    /// The slot as the author wrote it (through any hoisting of nested
    /// calls), for a message that quotes an argument. `None` where the
    /// caller has no slot's text; such a message then quotes nothing.
    pub written: Option<String>,
    /// Each nested call hoisted out of the slot, by the name it was bound to,
    /// as the author wrote it.
    pub hoisted: HashMap<String, String>,
    /// Each plugin called inside the expression (a listen's filter, a
    /// wait's WHERE), for the checker to check as a call of its function is.
    pub(crate) plugin_calls: crate::families::plugin_calls::PendingPluginCalls,
    /// How deep the typing is in a hop's WHERE or ORDER BY: a call there is
    /// one the walk runs per record, judged wherever the walk is checked.
    pub(crate) in_hop_head: u32,
    /// Each record literal the text typed hands a call as its only argument,
    /// its members as written (`lone_record_arguments`): what a message
    /// about a plugin's call shows of it. Empty where the text is not known.
    pub(crate) lone_records: Vec<movement_parser::catalog::plugin_signature::MemberTexts>,
    /// The record a seeded typing reads bare fields off (`TypingSeed`).
    seeded_position: Option<Position>,
}

/// What a typing knew where it typed a value: the hop aliases bound and the
/// names proved present, for the value to be typed again as it was there.
#[derive(Debug, Clone, Default)]
pub(crate) struct TypingSeed {
    locals: IndexMap<String, Option<Position>>,
    narrowed_scalars: HashMap<String, Ty>,
    narrowed_roots: HashMap<String, Position>,
    hop_alias: Option<Option<String>>,
    position: Option<Position>,
}

impl TypingSeed {
    /// The alias of the hop whose WHERE was being typed, if it has one.
    pub(crate) fn hop_alias(&self) -> Option<&str> {
        self.hop_alias.as_ref().and_then(|alias| alias.as_deref())
    }
}

/// A field read with nothing else in it: `m.Labels`, or the same off a hop's alias.
fn is_plain_read(expr: &Expression) -> bool {
    match expr {
        Expression::Property { .. } | Expression::EdgeProperty { .. } => true,
        Expression::Traverse { steps, expression, .. } => steps.is_empty() && is_plain_read(expression),
        _ => false,
    }
}

/// The string literals a field is tested against: `== "a"`, `CONTAINS "a"`, `IN ["a", "b"]`;
/// none when the other side is anything else, so nothing is known of the values.
fn compared_literals(op: FilterOperator, right: &Expression) -> Option<Vec<String>> {
    if !matches!(op, FilterOperator::Eq | FilterOperator::Neq | FilterOperator::Contains | FilterOperator::In) {
        return None;
    }
    let literal = |e: &Expression| match e {
        Expression::Static { value: StaticValue::String(s) } => Some(s.clone()),
        _ => None,
    };
    let literals = match right {
        Expression::List { elements } => elements
            .iter()
            .map(|e| match e {
                ListElement::Expression(e) => literal(e),
                ListElement::Spread(_) => None,
            })
            .collect::<Option<Vec<_>>>()?,
        other => vec![literal(other)?],
    };
    (!literals.is_empty()).then_some(literals)
}

impl<'a> Typing<'a> {
    pub fn new(env: &'a dyn TypeEnv, span: Span) -> Self {
        Typing {
            env,
            span,
            locals: IndexMap::new(),
            awaited: false,
            address: false,
            describing: false,
            step_root: None,
            last_edge_schema: None,
            last_landings: Vec::new(),
            last_ordering: CollectionOrder::Unknown,
            last_ordering_edge: None,
            last_holds: WalkHolds::Many,
            watchable_reads: Vec::new(),
            diagnostics: Vec::new(),
            write_target: None,
            bare_walk_names: IndexMap::new(),
            hop_where: None,
            unfetched_hops: Vec::new(),
            narrowed_scalars: HashMap::new(),
            narrowed_roots: HashMap::new(),
            read_types: HashMap::new(),
            exact_types: HashMap::new(),
            bare_names: HashMap::new(),
            compared_with: None,
            walk_orderings: HashMap::new(),
            walk_holds: HashMap::new(),
            walk_destinations: HashMap::new(),
            closure_operand_refused: std::collections::HashSet::new(),
            observed: None,
            written: None,
            hoisted: HashMap::new(),
            plugin_calls: Default::default(),
            in_hop_head: 0,
            lone_records: Vec::new(),
            seeded_position: None,
        }
    }

    /// Drops the plugin calls this typing found, unjudged. Only for a
    /// typing that reads names or a type off an expression checked in full
    /// elsewhere: a wait's, a listen's or a block's walk by `walk_steps_of`,
    /// which judges them; any other expression by its slot's check, which
    /// refuses a plugin call nested in it (`MOV_CALL_NESTED`) until it is
    /// bound first. Each caller says which.
    pub(crate) fn drop_plugin_calls(&mut self) {
        drop(self.plugin_calls.drain());
    }

    /// A slot's own check: the calls a walk's WHERE or ORDER BY in it makes,
    /// which the walk takes, for the checker to judge as calls; every other
    /// call nested in the slot is refused (`MOV_CALL_NESTED`) and dropped.
    pub(crate) fn take_hop_calls(&mut self) -> Vec<crate::families::plugin_calls::PendingPluginCall> {
        self.plugin_calls.drain().into_iter().filter(|call| call.in_hop_head).collect()
    }

    /// The members as written of the record literal `written`, where the text
    /// typed holds one record with its keys in that order, or several that
    /// read the same.
    pub(crate) fn lone_record_written(&self, written: &Expression) -> Option<movement_parser::catalog::plugin_signature::MemberTexts> {
        let Expression::Object { entries } = written else { return None };
        let keys: Vec<&str> = entries.iter().map(|entry| match entry {
            movement_parser::lowering::expression::ObjectMember::Entry { key, .. } => Some(key.as_str()),
            movement_parser::lowering::expression::ObjectMember::Spread(_) => None,
        }).collect::<Option<_>>()?;
        let mut alike = self.lone_records.iter().filter(|members| members.iter().map(|(key, _)| key.as_str()).eq(keys.iter().copied()));
        let first = alike.next()?;
        alike.all(|other| other == first).then(|| first.clone())
    }

    /// What this typing knows at this point of the expression, read off
    /// `position` (`TypingSeed`).
    pub(crate) fn seed(&self, position: Option<&Position>) -> TypingSeed {
        TypingSeed {
            position: position.cloned(),
            locals: self.locals.clone(),
            narrowed_scalars: self.narrowed_scalars.clone(),
            narrowed_roots: self.narrowed_roots.clone(),
            hop_alias: self.hop_where.as_ref().map(|h| h.alias.clone()),
        }
    }

    /// A typing that knows what `seed` knew.
    pub(crate) fn seeded(env: &'a dyn TypeEnv, span: Span, seed: Option<&TypingSeed>) -> Self {
        let mut typing = Typing::new(env, span);
        if let Some(seed) = seed {
            typing.locals = seed.locals.clone();
            typing.narrowed_scalars = seed.narrowed_scalars.clone();
            typing.narrowed_roots = seed.narrowed_roots.clone();
            typing.hop_where = seed.hop_alias.clone().map(|alias| HopWhere { alias });
            typing.seeded_position = seed.position.clone();
        }
        typing
    }

    pub fn report(&mut self, code: &str, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(code, message, self.span));
    }

    /// What a site whose arms are these types is under the union rule;
    /// `old` where that is the same value.
    fn joined_records(&self, types: &[Ty], old: Option<Ty>) -> Option<Ty> {
        joined_under(one_record_of(types), old)
    }

    /// The name the step being typed is taken off, when the author wrote one
    /// (not a nested call's).
    fn named_root(&self) -> Option<String> {
        self.step_root.clone().filter(|root| !crate::families::calls::is_nested_call_name(root.trim_matches('`')))
    }

    /// `probeEach`: one step (a field read, an edge hop) off every record a
    /// `OneOf` may be — what every member offers, or a refusal naming the
    /// member that does not offer it. The first refusal among a member's
    /// reports is the union's, said of that member under its own code or
    /// the one `refusal` gives; anything that is no refusal (a warning) is
    /// said as it was.
    fn probe_each<T>(
        &mut self,
        members: &[Position],
        mut step: impl FnMut(&mut Self, &Position) -> Option<T>,
        refusal: impl Fn(&Position, &str) -> (Option<&'static str>, String),
    ) -> Option<Vec<Option<T>>> {
        let mut answers = Vec::new();
        for member in members {
            let before = self.diagnostics.len();
            let answer = step(self, member);
            let gathered = self.diagnostics.split_off(before);
            if let Some(refused) = gathered.iter().find(|d| d.is_error()) {
                let (code, message) = refusal(member, refused.message.strip_suffix('.').unwrap_or(&refused.message));
                self.report(code.unwrap_or(&refused.code.clone()), message);
                return None;
            }
            self.diagnostics.extend(gathered);
            answers.push(answer);
        }
        Some(answers)
    }

    /// `stepEdge`: one edge step off `from`, reported.
    fn step_edge(&mut self, from: Option<&Position>, edge: &EdgeStep) -> (Option<Position>, Option<EdgeSchema>) {
        let landing = from.map(|f| if self.describing { edge_landing_describing(f, &edge.edge_type_id) } else { edge_landing(f, &edge.edge_type_id) });
        let unselected = match (&landing, edge.expression_filter.as_deref()) {
            (Some(EdgeLanding::Landed { landing, .. }), Some(filter)) if refine_selected(landing, filter).is_none() => unselected_members(landing, filter),
            _ => None,
        };
        if let Some((type_name, members)) = unselected {
            let instance = match from {
                Some(Position::Position(p)) => p.instance.name.clone(),
                Some(Position::Meta { instance }) => instance.name.clone(),
                _ => String::new(),
            };
            let message = unselected_message(&instance, type_name, members, edge);
            self.report(codes::UNKNOWN_POSITION, message);
            let schema = match &landing {
                Some(EdgeLanding::Landed { edge, .. }) => edge.clone(),
                _ => None,
            };
            crate::families::walks::observe_step(self, from, edge, landing.as_ref());
            return (None, schema);
        }
        let stepped = match &landing {
            // A record reached through a function's parameter is the
            // caller's record's child: what the body needs of it is the
            // parameter's need. What a write types carries on.
            Some(EdgeLanding::Landed { landing, edge: schema }) => {
                let selected = self.selected_member(landing.clone(), edge.expression_filter.as_deref());
                let typed = from.and_then(|from| super::position::write_typed_past(from, &edge.edge_type_id));
                (super::position::with_parameter_of(from, Some(super::position::with_write_typed(selected, typed))), schema.clone())
            }
            Some(EdgeLanding::Untyped { edge }) => (None, edge.clone()),
            _ => (None, None),
        };
        crate::families::walks::observe_step(self, from, edge, landing.as_ref());
        stepped
    }

    /// Where a hop's WHERE narrows its landing, by the one rule the engine
    /// reads the hop's records by (`pinned_member::selected_member`).
    fn selected_member(&self, target: Position, filter: Option<&Expression>) -> Position {
        let Some(filter) = filter else { return target };
        let selected = match &target {
            Position::Position(p) => selected_member(&p.instance.schema, &p.position, filter).and_then(|selected| position_ref_in(&p.instance, &selected.reads_as)),
            _ => None,
        };
        match (selected, &target) {
            // The member is still one of the type: a parameter of the type accepts it.
            (Some(Position::Position(mut member)), Position::Position(of)) if member.position != of.position => {
                member.narrows = member.narrows.or_else(|| Some(of.position.clone()));
                Position::Position(member)
            }
            (Some(member), _) => member,
            (None, _) => target,
        }
    }

    /// `stepEveryMember`: `who-[:edge]->` off one of several records — every
    /// member's landing, joined.
    fn step_every_member(&mut self, members: &[Position], edge: &EdgeStep) -> Option<Position> {
        let union = describe_position(&Position::OneOf(members.to_vec()));
        let name = edge.edge_type_id.clone();
        let subject = self.named_root().map(|root| Subject { step: format!("{root}-[:{}]->", crate::families::names::spell_name(&name)), name: root });
        let past_union = member_only(members, |member| !matches!(edge_landing(member, &name), EdgeLanding::Unknown { .. }), subject.as_ref());
        let landings = self.probe_each(members, |t, member| t.step_edge(Some(member), edge).0, |member, refused| match &past_union {
            Some(MemberOnly { since, narrowing }) => (
                Some(codes::UNION_MEMBER_ONLY),
                format!(
                    "'-[:{name}]->' can't be walked here: {since}, and it walks only what every one of them has — {} refuses it ({refused}). {narrowing}, or walk what every one of them has",
                    describe_position(member)
                ),
            ),
            None => (
                None,
                format!(
                    "'-[:{name}]->' can't be walked here: this may be {union}, and it walks only what every one of them has — {} refuses it ({refused}). Walk it where you know which record you hold",
                    describe_position(member)
                ),
            ),
        })?;
        let landings: Vec<Position> = landings.into_iter().collect::<Option<_>>()?;
        join_positions(&landings.iter().collect::<Vec<_>>()).map(|joined| joined.position)
    }

    /// `readEveryMember`: `who.Name` off one of several records — every
    /// member's field, joined.
    fn read_every_member(&mut self, members: &[Position], property: &str) -> Option<Ty> {
        let union = describe_position(&Position::OneOf(members.to_vec()));
        let subject = self.named_root().map(|root| Subject { step: format!("{root}.{}", crate::families::names::spell_name(property)), name: root });
        let past_union = member_only(members, |member| lookup_property_type(Some(member), property).is_some(), subject.as_ref());
        let types = self.probe_each(members, |t, member| t.read_property(Some(member), property), |member, refused| match &past_union {
            Some(MemberOnly { since, narrowing }) => (
                Some(codes::UNION_MEMBER_ONLY),
                format!(
                    "'{property}' can't be read here: {since}, and it reads only what every one of them has — {} refuses it ({refused}). {narrowing}, or read what every one of them has",
                    describe_position(member)
                ),
            ),
            None => (
                None,
                format!(
                    "'{property}' can't be read here: this may be {union}, and it reads only what every one of them has — {} refuses it ({refused}). Read it where you know which record you hold",
                    describe_position(member)
                ),
            ),
        })?;
        let types: Vec<Ty> = types.into_iter().collect::<Option<_>>()?;
        join_field_types(&types)
    }

    /// `refuseClosureAsData`: a value whose type is — or may be, or holds —
    /// a closure is refused where it would be kept.
    pub fn refuse_closure_as_data(&mut self, expr: &Expression, ty: Option<&Ty>, where_: &str) {
        if self.closure_operand_refused.contains(&key(expr)) {
            return;
        }
        if crate::types::field::may_be_closure(ty) || crate::types::field::may_be_closure(self.may_hold_type(expr).as_ref()) {
            self.report(crate::codes::CLOSURE_NOT_DATA, crate::types::field::closure_not_data_message(where_));
        }
    }

    /// `refuseClosureOperands`: a closure as an operand
    /// of a value expression, refused once for the whole expression, which
    /// is remembered so a list or map holding it does not say so again. True
    /// when it fired.
    pub fn refuse_closure_operands(&mut self, operands: &[(&Expression, Option<&Ty>)], whole: &Expression, operation: &str) -> bool {
        let closure = operands.iter().any(|(operand, ty)| {
            crate::types::field::may_be_closure(*ty) || crate::types::field::may_be_closure(self.may_hold_type(operand).as_ref())
        });
        if !closure {
            return false;
        }
        self.report(crate::codes::CLOSURE_NOT_DATA, crate::types::field::closure_not_data_message(&format!("a value {operation} is")));
        self.closure_operand_refused.insert(key(whole));
        true
    }

    /// `reportUndescribedEvent`: a read off `name` — a field, a hop — where
    /// `name` is a movement parameter whose event the catalog does not
    /// describe, and nothing in this expression has given it a type.
    fn report_undescribed_event(&mut self, name: &str) {
        if self.narrowed_roots.contains_key(name) || self.locals.contains_key(name) {
            return;
        }
        let Some(event) = self.env.undescribed_event(name) else { return };
        self.diagnostics.push(crate::families::walks::undescribed_event_diagnostic(name, &event, self.span));
    }

    pub fn report_with(&mut self, code: &str, message: impl Into<String>, severity: Severity) {
        let mut diagnostic = Diagnostic::error(code, message, self.span);
        diagnostic.severity = Some(severity);
        self.diagnostics.push(diagnostic);
    }

    /// `reportWalkOffMaybeAbsent`: a walk inside an expression
    /// (`COUNT(found-[c:co]->)`, `EXISTS(found-[:a]->)`, a hop read in a write
    /// field) off a name that may hold no record is refused, as a block's walk
    /// is: the run fails at the hop when the record is absent. `EXISTS(found)`
    /// has no hop and answers false for an absent record, so it is no walk.
    fn report_walk_off_maybe_absent(&mut self, alias_root: Option<&str>, steps: &[TraversalStep], expression: &Expression, start: Option<&Position>) {
        let (Some(name), Some(Position::MaybeEmpty(_))) = (alias_root, start) else { return };
        let hops = !steps.is_empty() || matches!(expression, Expression::Exists { steps, .. } if !steps.is_empty());
        if !hops {
            return;
        }
        self.report(
            codes::ABSENT_REQUIRED,
            format!("'{name}' may be absent, and a walk inside an expression off a record that is not there fails the run. Guard the walk: 'if ({name} != null) {{ … }}'."),
        );
    }

    /// MOV_HOP_ALIAS_REPEATED: one walk naming two of its hops alike. A name
    /// means one thing everywhere it is visible, and each later reader would
    /// otherwise have to guess which hop it names.
    fn report_alias_repeated(&mut self, alias: &str, first: &str, second: &str) {
        let spelled = crate::families::names::spell_name(alias);
        self.report(
            codes::HOP_ALIAS_REPEATED,
            format!(
                "'{spelled}' names two hops of this walk, '-[{spelled}:{}]->' and '-[{spelled}:{}]->' — a name means one thing everywhere it is visible: give each hop its own alias",
                crate::families::names::spell_name(first),
                crate::families::names::spell_name(second)
            ),
        );
    }

    /// The type a node was read as (widened), once typed.
    pub fn read_type_of(&self, expr: &Expression) -> Option<&Option<Ty>> {
        self.read_types.get(&key(expr))
    }

    /// The type a node was typed as before widening, once typed.
    pub fn exact_type_of(&self, expr: &Expression) -> Option<&Option<Ty>> {
        self.exact_types.get(&key(expr))
    }

    /// A traversal's own walk, once typed: its order and its last edge.
    pub fn walk_ordering_of(&self, expr: &Expression) -> Option<&(CollectionOrder, Option<String>)> {
        self.walk_orderings.get(&key(expr))
    }

    /// How many records a traversal holds, once typed.
    pub fn walk_holds_of(&self, expr: &Expression) -> Option<WalkHolds> {
        self.walk_holds.get(&key(expr)).copied()
    }

    /// Where a traversal landed, once typed.
    pub fn walk_destination_of(&self, expr: &Expression) -> Option<&Position> {
        self.walk_destinations.get(&key(expr))
    }

    /// The bare name a node reads, once typed.
    pub fn bare_name_of(&self, expr: &Expression) -> Option<&str> {
        self.bare_names.get(&key(expr)).map(String::as_str)
    }

    // ── Names ──

    /// `rootType`: a name on the arrow plane.
    pub fn root_type(&self, name: &str) -> Option<Position> {
        if let Some(narrowed) = self.narrowed_roots.get(name) {
            return Some(narrowed.clone());
        }
        if let Some(local) = self.locals.get(name) {
            return local.clone();
        }
        self.env.resolve_root(name)
    }

    /// The records `name` was declared as, before any test narrowed it.
    pub fn unnarrowed_root_type(&self, name: &str) -> Option<Position> {
        self.env.resolve_unnarrowed_root(name)
    }

    /// `scalarType`: a name on the dot plane.
    pub fn scalar_type(&self, name: &str) -> Option<Ty> {
        if let Some(narrowed) = self.narrowed_scalars.get(name) {
            return Some(narrowed.clone());
        }
        self.env.resolve_scalar(name)
    }

    /// `bareNameType`: a name read as a value.
    pub fn bare_name_type(&self, name: &str) -> Option<Ty> {
        if let Some(scalar) = self.scalar_type(name) {
            return Some(scalar);
        }
        let record = record_value_of(self.root_type(name).as_ref()).or_else(|| self.env.is_record_name(name).then(|| Ty::Record(None)))?;
        Some(match self.env.plural_order_of(name) {
            Some(order) => list_of(record, order),
            None => record,
        })
    }

    /// `walkStart`: where a walk off `name` starts.
    pub fn walk_start(&self, name: &str) -> Option<Position> {
        if let Some(root) = self.root_type(name) {
            return Some(root);
        }
        let scalar = self.scalar_type(name);
        // A tuple of records walks as the list it widens to, its members
        // joined by the union rule, so a walk off `[lead, co]` asks every member.
        let walked = match scalar.as_ref().map(strip_absent) {
            Some(Ty::Tuple { .. }) => widen_tuples_joining(scalar.clone()),
            _ => scalar.clone(),
        };
        let Some(position) = record_head_position(walked.as_ref()) else {
            // A name a condition or a function's answer bound to a record
            // that may be absent holds no value of its own type, only what it
            // may hold (`x = flag ? only(walk) : null`): a walk off it starts
            // from a record that may be there or not, as `only(walk)` does.
            return absent_record_position(&self.env.resolve_may_hold(name)?).map(|position| Position::MaybeEmpty(Box::new(position)));
        };
        if !matches!(position, Position::MaybeEmpty(_))
            && is_maybe_absent(scalar.as_ref())
            && scalar.as_ref().is_some_and(|s| matches!(strip_absent(s), Ty::Record(_)))
        {
            return Some(Position::MaybeEmpty(Box::new(position)));
        }
        Some(position)
    }

    /// `nameMayBeAbsent`: `None` when nothing is known of the name.
    pub fn name_may_be_absent(&self, name: &str) -> Option<bool> {
        if let Some(scalar) = self.scalar_type(name) {
            return Some(crate::types::field::may_be_absent(&scalar));
        }
        self.root_type(name).map(|node| matches!(node, Position::MaybeEmpty(_)))
    }

    // ── Entry points ──

    /// `infer`: the type a value is read as (a tuple at the top widened to its list).
    pub fn infer(&mut self, expr: &Expression) -> Option<Ty> {
        let exact = self.infer_exact(expr);
        self.widen(exact)
    }

    /// `inferExact`: the type before widening.
    pub fn infer_exact(&mut self, expr: &Expression) -> Option<Ty> {
        let position = self.seeded_position.clone();
        self.infer_exact_at(expr, position.as_ref())
    }

    /// Program text this walk's messages suggest, in the program's spelling.
    pub fn code(&self, text: &str) -> String {
        movement_parser::surface::phrase::spell_code(text)
    }

    fn widen(&mut self, ty: Option<Ty>) -> Option<Ty> {
        if let Some(mixed) = mixed_tuple_message(ty.as_ref()) {
            self.report(codes::LIST_MIXED, mixed);
        }
        widen_tuples_joining(ty)
    }

    /// A hop landing on `landing`: its name holds the record, and its WHERE
    /// is typed there. A walk's hop and a type test's hop are typed by this
    /// one rule.
    pub fn hop_landing(&mut self, edge: &movement_parser::lowering::expression::EdgeStep, landing: Option<&Position>) {
        if let Some(alias) = &edge.alias {
            self.locals.insert(alias.clone(), landing.cloned());
        }
        if let Some(filter) = &edge.expression_filter {
            let outer = self.hop_where.replace(HopWhere { alias: edge.alias.clone() });
            self.in_hop_head += 1;
            let condition = self.infer_at(filter, landing);
            self.in_hop_head -= 1;
            crate::families::values::refuse_list_condition(self, filter, condition.as_ref());
            self.hop_where = outer;
        }
    }

    /// An argument of a call: a hop's alias written bare hands over the
    /// record it names, as a variable naming a record does.
    fn call_argument(&mut self, arg: &Expression, position: Option<&Position>) -> Option<Ty> {
        let name = match arg {
            Expression::Property { property_type_id: name, field_only: false } | Expression::EdgeProperty { property_type_id: name, field_only: false } | Expression::AliasRef { name } => name,
            _ => return self.infer_at(arg, position),
        };
        let Some(landing) = self.locals.get(name) else { return self.infer_at(arg, position) };
        let ty = landing.clone().map(|landing| Ty::Record(Some(Rc::new(landing))));
        self.read_types.insert(key(arg), ty.clone());
        ty
    }

    /// `inferAt`: `expr` read with `position` as the record its bare names read.
    pub fn infer_at(&mut self, expr: &Expression, position: Option<&Position>) -> Option<Ty> {
        let exact = self.infer_exact_at(expr, position);
        let ty = self.widen(exact);
        self.read_types.insert(key(expr), ty.clone());
        ty
    }

    pub fn infer_exact_at(&mut self, expr: &Expression, position: Option<&Position>) -> Option<Ty> {
        let ty = self.type_exact_at(expr, position);
        self.exact_types.insert(key(expr), ty.clone());
        ty
    }

    // ── Narrowing ──

    /// `expr` read where each of `assumed` (a condition, and whether it holds)
    /// is known, outermost first: a conditional's arm read by what its
    /// condition proves, as `infer_at` reads it.
    pub fn infer_under(&mut self, assumed: &[(&Expression, bool)], expr: &Expression) -> Option<Ty> {
        let Some(((condition, holds), rest)) = assumed.split_first() else {
            return self.infer(expr);
        };
        let proofs = {
            let mut type_of = |o: &Expression| self.infer_at(o, None);
            if *holds { condition_proofs(condition, &mut type_of) } else { negative_condition_proofs(condition, &mut type_of) }
        };
        self.with_presence(&proofs, None, |t, _| t.infer_under(rest, expr))
    }

    /// `withPresence`: runs `body` with what `proofs` prove present narrowed,
    /// then restores the names as they were.
    pub fn with_presence<T>(&mut self, proofs: &[PresenceProof], position: Option<&Position>, body: impl FnOnce(&mut Self, Option<&Position>) -> T) -> T {
        let restore_scalars = self.narrowed_scalars.clone();
        let restore_roots = self.narrowed_roots.clone();
        let mut narrowed_position = position.cloned();
        let same_entry: Vec<PresenceProof> = proofs.iter().flat_map(|p| self.env.same_entry(p)).collect();
        for proof in proofs.iter().chain(&same_entry) {
            match proof {
                PresenceProof::Binding { root } => {
                    let field = narrowed_position.as_ref().and_then(|p| narrow_present(p, root));
                    if let Some(present) = field {
                        if let Some(alias) = self.hop_where.as_ref().and_then(|h| h.alias.clone()) {
                            self.narrowed_roots.insert(alias, present.clone());
                        }
                        narrowed_position = Some(present);
                        continue;
                    }
                    if let Some(current) = self.scalar_type(root) {
                        self.narrowed_scalars.insert(root.clone(), strip_absent(&current).clone());
                        continue;
                    }
                    if let Some(present) = self.root_type(root).as_ref().and_then(narrow_present_node) {
                        self.narrowed_roots.insert(root.clone(), present);
                    } else if self.root_type(root).is_none()
                        && let Some(present) = self.env.resolve_may_hold(root).as_ref().and_then(absent_record_position)
                    {
                        self.narrowed_roots.insert(root.clone(), present);
                    }
                }
                PresenceProof::Field { root, path } => {
                    if let Some(dict) = self.dict_with_path_present(root, path) {
                        self.narrowed_scalars.insert(root.clone(), dict);
                        continue;
                    }
                    if let Some((held, maybe_absent)) = self.held_by_name(root) {
                        if let Some(present) = narrow_held(&held, maybe_absent, path) {
                            self.narrowed_scalars.insert(root.clone(), present);
                        }
                        continue;
                    }
                    if let Some(present) = self.walk_start(root).as_ref().and_then(|r| narrow_present_path(r, path)) {
                        self.narrowed_roots.insert(root.clone(), present);
                    }
                }
                PresenceProof::Choice { root, field, text, equal } => {
                    if let Some(narrowed) = self.root_type(root).and_then(|at| super::pinned_member::narrowed_by_choice(&at, field, text, *equal)) {
                        self.narrowed_roots.insert(root.clone(), narrowed);
                    }
                }
                PresenceProof::NonBlank { .. } | PresenceProof::Entry { .. } => {}
            }
        }
        let answer = body(self, narrowed_position.as_ref());
        self.narrowed_scalars = restore_scalars;
        self.narrowed_roots = restore_roots;
        answer
    }

    /// Narrows a name for the rest of a statement list (an `if` arm's body):
    /// the checker's half of a guard. The caller restores with `clear_narrowing`.
    pub fn narrow_scalar(&mut self, name: &str, ty: Ty) {
        self.narrowed_scalars.insert(name.to_string(), ty);
    }

    pub fn narrow_root(&mut self, name: &str, position: Position) {
        self.narrowed_roots.insert(name.to_string(), position);
    }

    fn dict_with_path_present(&self, name: &str, path: &[String]) -> Option<Ty> {
        if self.root_type(name).is_some() {
            return None;
        }
        dict_with_path_present(&self.scalar_type(name)?, path)
    }

    fn infer_logical(&mut self, op: LogicalOp, operands: &[Expression], position: Option<&Position>) {
        self.walk_logical(op, operands, 0, position);
    }

    fn walk_logical(&mut self, op: LogicalOp, operands: &[Expression], index: usize, at: Option<&Position>) {
        let Some(operand) = operands.get(index) else { return };
        self.infer_at(operand, at);
        if index == operands.len() - 1 {
            return;
        }
        let proofs = {
            let mut type_of = |o: &Expression| match self.read_types.get(&key(o)) {
                Some(known) => known.clone(),
                None => self.infer_at(o, at),
            };
            match op {
                LogicalOp::And => condition_proofs(operand, &mut type_of),
                LogicalOp::Or => negative_condition_proofs(operand, &mut type_of),
            }
        };
        self.with_presence(&proofs, at, |t, narrowed| t.walk_logical(op, operands, index + 1, narrowed));
    }

    // ── Walks ──

    fn hop_ordering(&self, from: Option<&Position>, has_order_by: bool, edge: &str, schema: Option<&EdgeSchema>) -> CollectionOrder {
        if has_order_by {
            return CollectionOrder::Ordered;
        }
        let Some(from) = from else { return CollectionOrder::Unknown };
        let sequenced = |s: Option<&EdgeSchema>| match s {
            None => CollectionOrder::Unknown,
            Some(s) if s.sequenced.is_some() => CollectionOrder::Ordered,
            Some(_) => CollectionOrder::Unordered,
        };
        match from {
            Position::Extract { .. } => CollectionOrder::Ordered,
            Position::Meta { instance } => {
                if instance.schema.collections.contains_key(edge) {
                    CollectionOrder::Unordered
                } else {
                    CollectionOrder::Unknown
                }
            }
            Position::Local(local) => sequenced(local.edges.as_ref().and_then(|e| e.get(edge)).map(|e| &e.schema)),
            _ => sequenced(schema),
        }
    }

    /// `walkSteps`: where a walk from `start` lands, its aliases bound.
    pub fn walk_steps(&mut self, start: Option<Position>, steps: &[TraversalStep], awaited: bool) -> Option<Position> {
        // A walk from a connection is listed before the walks its WHEREs make.
        let listed = match (&self.observed, &start) {
            (Some(observed), Some(Position::Meta { .. })) if !self.describing && !self.address => Some((observed.walks.len(), start.clone())),
            _ => None,
        };
        let mut root = self.step_root.take();
        let mut landings = Vec::new();
        let mut current = start;
        let mut ordering = CollectionOrder::Unknown;
        let mut ordering_edge = None;
        let mut sequence: Option<(CollectionOrder, String)> = None;
        let mut holds = WalkHolds::One;
        // What this walk's last hop was: a walk a hop's WHERE reads (`r.Body
        // == founder-[:Company]->.Name`, a field of a record the run holds)
        // is typed with this same state, and its own last hop is not this one.
        let mut last_edge_schema = None;
        let mut named: Vec<(&str, &str)> = Vec::new();
        let unfetched = std::mem::take(&mut self.unfetched_hops);
        for (index, step) in steps.iter().enumerate() {
            self.awaited = awaited;
            if let TraversalStep::Edge(edge) = step {
                if let Some(alias) = &edge.alias {
                    if let Some((_, first)) = named.iter().find(|(name, _)| name == alias) {
                        self.report_alias_repeated(alias, first, &edge.edge_type_id);
                    }
                    named.push((alias, &edge.edge_type_id));
                }
            }
            match step {
                TraversalStep::Edge(edge) => {
                    let from = current.clone();
                    let union = match &from {
                        Some(Position::OneOf(members)) => Some(members),
                        Some(Position::MaybeEmpty(of)) => match &**of {
                            Position::OneOf(members) => Some(members),
                            _ => None,
                        },
                        _ => None,
                    };
                    self.step_root = root.take();
                    let (next, schema) = match union {
                        Some(members) if !edge.edge_type_id.starts_with('#') => (self.step_every_member(members, edge), None),
                        _ => self.step_edge(from.as_ref(), edge),
                    };
                    self.step_root = None;
                    last_edge_schema = schema.clone();
                    let hop_order =
                        self.hop_ordering(from.as_ref(), edge.cardinality.as_ref().is_some_and(|c| c.order_by.is_some()), &edge.edge_type_id, schema.as_ref());
                    // The walk's order: a hop that lands on at most one record
                    // off each keeps the order the hops before it gave; a hop
                    // that holds many after hops in no order leaves it in no
                    // order, whatever its own; otherwise it is the hop's own.
                    // Until a hop holds many the walk is no sequence yet, and
                    // a walk of such hops alone is ordered as its last hop.
                    let many = hop_holds(from.as_ref(), edge, schema.as_ref(), next.as_ref()) == WalkHolds::Many;
                    match sequence {
                        Some((CollectionOrder::Unordered, _)) if many => {}
                        Some(_) if !many => {}
                        _ if many => sequence = Some((hop_order, edge.edge_type_id.clone())),
                        _ => {}
                    }
                    (ordering, ordering_edge) = match &sequence {
                        Some((order, edge)) => (*order, Some(edge.clone())),
                        None => (hop_order, Some(edge.edge_type_id.clone())),
                    };
                    crate::families::walks::observe_hop_order(self, edge, hop_order);
                    self.hop_landing(edge, next.as_ref());
                    if let Some(order_by) = edge.cardinality.as_ref().and_then(|c| c.order_by.as_deref()) {
                        self.in_hop_head += 1;
                        let key_ty = self.infer_at(order_by, next.as_ref());
                        self.in_hop_head -= 1;
                        crate::families::values::ordering_key(self, order_by, key_ty.as_ref(), &format!("ORDER BY on '{}'", edge.edge_type_id));
                    }
                    crate::families::walks::observe_hop(self, from.as_ref(), edge, next.as_ref(), !unfetched.contains(&index));
                    holds = holds.then(hop_holds(from.as_ref(), edge, schema.as_ref(), next.as_ref()));
                    current = next;
                }
                TraversalStep::MetaEdge(meta) => {
                    holds = WalkHolds::Many;
                    if let Some(alias) = &meta.alias {
                        self.locals.insert(alias.clone(), None);
                    }
                    if let Some(filter) = &meta.expression_filter {
                        self.infer_at(filter, None);
                    }
                    current = None;
                }
                TraversalStep::LinkBack {} | TraversalStep::Resource(_) => {
                    holds = WalkHolds::Many;
                    current = None;
                }
            }
            root = None;
            landings.push(current.clone());
        }
        self.awaited = awaited;
        if let Some((at, start)) = listed
            && let Some(walk) = crate::walk_list::noted(start.as_ref(), steps, &landings, awaited)
            && let Some(observed) = self.observed.as_mut()
        {
            observed.walks.insert(at, walk);
        }
        self.last_edge_schema = last_edge_schema;
        self.last_landings = landings;
        self.last_ordering = ordering;
        self.last_ordering_edge = ordering_edge;
        self.last_holds = holds;
        current
    }

    /// Whether a walk off `root` starts at one record: a record a name holds
    /// (a parameter, a hop's alias, a name bound to one record, a write's or
    /// a match's handle). A name that
    /// holds a list of records, a walk with no name to start at (one written
    /// relative to where it is read) and a name the checker cannot type
    /// start at many, as every walk did.
    pub(crate) fn starts_at_one_record(&self, root: Option<&str>) -> bool {
        let Some(root) = root else { return false };
        if let Some(scalar) = self.scalar_type(root) {
            return matches!(strip_absent(&scalar), Ty::Record(Some(_)));
        }
        matches!(self.root_type(root), Some(Position::Position(_) | Position::Handle(_) | Position::MaybeEmpty(_))) && self.env.plural_order_of(root).is_none()
    }

    /// The order of the records a name holds many of (a block's records, a
    /// list of records a name is bound to), `None` for a name that holds one
    /// record or none.
    fn records_held_by(&self, root: &str) -> Option<CollectionOrder> {
        if let Some(order) = self.env.plural_order_of(root) {
            return Some(order);
        }
        let held = self.scalar_type(root).filter(|held| matches!(strip_absent(held), Ty::List { .. } | Ty::Tuple { .. }))?;
        collection_element_of(&held).filter(|member| matches!(strip_absent(member), Ty::Record(_) | Ty::HeldRecord(_)))?;
        Some(collection_order_of(Some(&held)))
    }

    /// `readProperty`, the typing half: a dot read off `position`. The walks
    /// family reports an unknown or ambiguous property.
    pub fn read_property(&mut self, position: Option<&Position>, property: &str) -> Option<Ty> {
        match position {
            Some(Position::OneOf(members)) => return self.read_every_member(members, property),
            Some(Position::MaybeEmpty(of)) if matches!(**of, Position::OneOf(_)) => {
                let Position::OneOf(members) = &**of else { unreachable!() };
                return self.read_every_member(members, property).map(maybe_absent);
            }
            _ => {}
        }
        let ty = match position {
            Some(Position::Extract { node, present }) => self.read_extract_field(node, property).map(|t| {
                if present.contains(property) { strip_absent(&t).clone() } else { t }
            }),
            Some(Position::MaybeEmpty(of)) if matches!(**of, Position::Extract { .. }) => {
                let Position::Extract { node, present } = &**of else { unreachable!() };
                let read = self.read_extract_field(node, property);
                read.map(|t| maybe_absent(if present.contains(property) { strip_absent(&t).clone() } else { t }))
            }
            _ => lookup_property_type(position, property),
        };
        crate::families::walks::observe_read(self, position, property, ty.as_ref());
        ty
    }

    /// `readExtractField` (the extraction family's).
    fn read_extract_field(&mut self, node: &super::position::ExtractNode, property: &str) -> Option<Ty> {
        crate::families::extraction::read_extract_field(self, node, property)
    }

    /// `dictMemberRead`: `d.key` off a name holding a dict.
    fn dict_member_read(&mut self, alias_root: Option<&str>, steps: &[TraversalStep], member: &Expression, optional: bool) -> Option<Option<Ty>> {
        let root = alias_root?;
        if !steps.is_empty() || self.root_type(root).is_some() {
            return None;
        }
        let held = self.scalar_type(root)?;
        self.read_dict_member(&held, member, &crate::families::values::quote_name(root), DictRead { within: false, optional })
    }

    /// A dot read off a record, `root` (where no hop comes between), that is
    /// not a field read: a name that is one of the record's edges, or a read
    /// on past the field (`n.subject.title`). The engine reads a record's
    /// field whole and nothing past it, so such a read fails every run that
    /// reaches it, and is refused — except past a field that holds a record
    /// (`c.Current.Stage`), a value read on as the record it is: reading
    /// through a reference would hide a fetch, and a held record has none.
    /// `None` for any other read, typed as it always was.
    /// `held` is set when `record` is what a `record` field holds, so a
    /// refusal points at the live record.
    fn read_off_record(&mut self, root: Option<&str>, record: &Position, terminal: &Expression, held: Option<&HeldRead>) -> Option<Option<Ty>> {
        let (property, past) = match terminal {
            Expression::Property { property_type_id, .. } => (property_type_id.as_str(), None),
            Expression::Traverse { alias_root: Some(head), steps: past_steps, expression: past, optional } => (head.as_str(), Some((past_steps, &**past, *optional))),
            _ => return None,
        };
        let chain = dot_chain(terminal).unwrap_or_default();
        let read = FieldRead { root, property, rest: chain.get(1..).unwrap_or_default() };
        // Past a held record the read is spelled from where it started (`m.Row.Owner`).
        let label = match held {
            Some(held) => format!("{}.{}", held.subject, crate::families::values::quote_name(property)),
            None => read.label(),
        };
        if crate::families::walks::report_edge_read_as_field(self, record, &read, held) {
            return Some(None);
        }
        let (past_steps, past, optional) = past?;
        let before = self.diagnostics.len();
        let field = self.read_property(Some(record), property);
        if self.diagnostics.len() > before {
            return Some(None);
        }
        if holds_record(record, property)
            && let Some(Ty::HeldRecord(fields)) = field.as_ref().map(strip_absent)
        {
            let held = HeldRead { spelled: format!("'{label}'"), subject: label, holder: read.root, held: fields };
            return Some(self.read_off_held(&held, Through { maybe_absent: is_maybe_absent(field.as_ref()), optional }, past_steps, past));
        }
        let next = match past {
            Expression::Property { property_type_id, .. } if past_steps.is_empty() => Some(property_type_id.as_str()),
            Expression::Traverse { alias_root: Some(next), .. } if past_steps.is_empty() => Some(next.as_str()),
            _ => None,
        };
        // In a hop's WHERE the name read on is spelled as a bare name.
        let read_on = match past {
            Expression::EdgeProperty { property_type_id, .. } if past_steps.is_empty() => Some(property_type_id.as_str()),
            _ => next,
        };
        match (field.as_ref().and_then(fieldless), read_on) {
            (Some((scalar, lists)), Some(next)) => {
                self.report_scalar_field_read(&ScalarFieldRead { root: read.label(), field: next.to_string(), scalar, lists, member: false });
            }
            _ => crate::families::walks::report_read_through_field(self, &read, field.as_ref(), next),
        }
        Some(None)
    }

    /// A read on past what a `record` field holds: its fields read as the
    /// record's do; a walk is refused, since a value has no edges. Through a
    /// record that may be absent, `.` is refused and `?.` reads absent when
    /// it is (TypeScript's `a?.b`), as the run answers it.
    fn read_off_held(&mut self, held: &HeldRead, through: Through, steps: &[TraversalStep], past: &Expression) -> Option<Ty> {
        let hops = walk_hops(steps, past);
        if !hops.is_empty() {
            crate::families::walks::report_walk_off_held(self, held, hops);
            return None;
        }
        if through.maybe_absent && !through.optional && let Some(field) = field_read_name(past) {
            crate::families::walks::report_read_through_absent(self, &held.subject, field);
        }
        let read = self.read_on_held(held, past);
        through.short_circuit(read)
    }

    fn read_on_held(&mut self, held: &HeldRead, past: &Expression) -> Option<Ty> {
        // Read on as the record it is once there, whether or not it was
        // proved present: a refused read says so once, where it is written.
        let fields = held.held.position.clone();
        match (self.read_off_record(None, &fields, past, Some(held)), past) {
            (Some(read), _) => read,
            // In a hop's WHERE the name read through the value is spelled
            // as a bare name; it is the value's field, never a variable.
            (None, Expression::EdgeProperty { property_type_id, .. }) => {
                let ty = self.read_property(Some(&fields), property_type_id);
                self.exact_types.insert(key(past), ty.clone());
                self.read_types.insert(key(past), ty.clone());
                ty
            }
            (None, _) => self.infer_at(past, Some(&fields)),
        }
    }

    /// `team.userFor(e)?.Level`, `(a ?? b).Name`: a field of the value an
    /// expression answers, typed as a name holding that value would type it.
    /// Where the answer may be none, `.` is refused and `?.` reads it, absent
    /// then: a call's answer is never narrowed, each call answering anew.
    fn read_answer_field(&mut self, answer: &Expression, ty: Option<&Ty>, field: &str, optional: bool) -> Option<Ty> {
        let ty = ty?;
        let spelled = match answer {
            Expression::Function { fn_, .. } if fn_ != "coalesce" => format!("{fn_}(…)"),
            _ => "this value".to_string(),
        };
        let quoted = crate::families::values::quote_name(field);
        // A list of records is read for each record's field, in their order.
        if let Some(member) = collection_element_of(ty).filter(|member| matches!(strip_absent(member), Ty::Record(Some(_)) | Ty::HeldRecord(_))) {
            let read = self.read_answer_field(answer, Some(&member), field, optional)?;
            return Some(list_of(read, collection_order_of(Some(ty))));
        }
        // A record value, or a union of them, is read by the one reader a name holding it uses.
        if records_among(ty).is_some() {
            let member = Expression::Property { property_type_id: field.to_string(), field_only: false };
            // A value no name or call stands for has no subject to show.
            let subject = if spelled == "this value" { "" } else { spelled.as_str() };
            return self.read_dict_member(ty, &member, subject, DictRead { within: false, optional })?;
        }
        let fields = match strip_absent(ty) {
            Ty::Record(Some(record)) => (**record).clone(),
            Ty::HeldRecord(held) => held.position.clone(),
            // Nothing says what json holds: a read off it is typed by nothing, as off a name.
            Ty::Json => return None,
            other => {
                // A call's answer keeps its own words; a value no call stands for is a value like a name's.
                if spelled == "this value"
                    && let Some((scalar, lists)) = fieldless(other)
                {
                    self.report_scalar_field_read(&ScalarFieldRead { root: String::new(), field: field.to_string(), scalar, lists, member: false });
                    return None;
                }
                let ty = crate::types::field::spell_type(other);
                let message = if spelled == "this value" { format!("this value answers {ty}, which has no field '{field}'") } else { format!("'{spelled}' answers {ty}, which has no field '{field}'") };
                self.report(codes::UNKNOWN_PROPERTY, message);
                return None;
            }
        };
        let may_be_none = is_maybe_absent(Some(ty));
        if may_be_none && !optional {
            let message = if spelled == "this value" {
                format!("this value may answer no record, and '.{quoted}' reads through it. Read it with `?.{quoted}` (absent when it answers none).")
            } else {
                format!("'{spelled}' may answer no record, and '{spelled}.{quoted}' reads through it. Read it with `{spelled}?.{quoted}` (absent when it answers none).")
            };
            self.report(codes::ABSENT_REQUIRED, message);
        }
        let read = self.read_property(Some(&fields), field);
        Through { maybe_absent: may_be_none, optional }.short_circuit(read)
    }

    /// A name holding what a `record` field holds (`r = c.Current`).
    fn held_by_name(&self, root: &str) -> Option<(Rc<HeldRecord>, bool)> {
        if self.root_type(root).is_some() {
            return None;
        }
        let held = self.scalar_type(root)?;
        match strip_absent(&held) {
            Ty::HeldRecord(fields) => Some((fields.clone(), is_maybe_absent(Some(&held)))),
            _ => None,
        }
    }

    /// `scalarFieldRead`: `t.Name` (and `t.Name.x`) where `t` holds a value
    /// with no fields, or a list of them — the field read off a value that
    /// has none.
    fn scalar_field_read(&self, alias_root: Option<&str>, steps: &[TraversalStep], member: &Expression) -> Option<ScalarFieldRead> {
        let root = alias_root?;
        if !steps.is_empty() || self.root_type(root).is_some() {
            return None;
        }
        let (scalar, lists) = fieldless(&self.scalar_type(root)?)?;
        let field = match member {
            Expression::Property { property_type_id, .. } => property_type_id.clone(),
            Expression::Traverse { alias_root: Some(key), .. } => key.clone(),
            _ => return None,
        };
        Some(ScalarFieldRead { root: root.to_string(), field, scalar, lists, member: false })
    }

    /// `reportScalarFieldRead`: refused.
    fn report_scalar_field_read(&mut self, read: &ScalarFieldRead) {
        let ScalarFieldRead { root, field, scalar, lists, member } = read;
        let (is, subject, bare) = scalar.nouns();
        let unnamed = root.is_empty() || root.starts_with('#') || crate::families::calls::is_nested_call_name(root);
        if *member {
            // A name the checker made stands for no name the program wrote.
            let made = root.trim_matches('`');
            let unnamed = unnamed || made.is_empty() || crate::families::calls::is_nested_call_name(made);
            let (what, holder) = if unnamed { ("this".to_string(), "it".to_string()) } else { (format!("'{root}'"), format!("'{root}'")) };
            let (members, came) = if *lists > 0 {
                (format!("a list of {}{bare}s", "lists of ".repeat(lists - 1)), format!("its members hold. Make every value {holder} may be a record, or read '{field}' off the records the {bare}s came from"))
            } else {
                (is.to_string(), format!("it holds. Make every value {holder} may be a record, or read '{field}' off the record the {bare} came from"))
            };
            let message = format!("{what} may be {members}, and {subject} has no fields — '{field}' is not something {came}");
            self.report(codes::TEXT_HAS_NO_FIELDS, message);
            return;
        }
        if *lists > 0 {
            let of = "lists of ".repeat(lists - 1);
            // A value no name stands for is named in words, never quoted as if it were code.
            let message = if root.is_empty() {
                format!("this is a list of {of}{bare}s, and {subject} has no fields — '{field}' is not something its members hold. Use the members themselves, or read '{field}' off the records the {bare}s came from")
            } else {
                format!("'{root}' is a list of {of}{bare}s, and {subject} has no fields — '{field}' is not something its members hold. Use the members themselves ('{root}'), or read '{field}' off the records the {bare}s came from")
            };
            self.report(codes::TEXT_HAS_NO_FIELDS, message);
            return;
        }
        // A nested call's staged value (`Text.upper(t).x`) has no name to show.
        let message = if unnamed {
            format!("this is {is}, and {subject} has no fields — '{field}' is not something it holds. Use the {bare} itself, or read '{field}' off the record the {bare} came from")
        } else {
            format!("'{root}' is {is}, and {subject} has no fields — '{field}' is not something it holds. Use the {bare} itself ('{root}'), or read '{field}' off the record the {bare} came from")
        };
        self.report(codes::TEXT_HAS_NO_FIELDS, message);
    }

    /// `subject` is the read's text up to the member (`d`, `d.a`).
    /// `read`: whether `d` is read inside a map already read, and whether
    /// through it with `?.`.
    fn read_dict_member(&mut self, held: &Ty, member: &Expression, subject: &str, read: DictRead) -> Option<Option<Ty>> {
        let through = Through { maybe_absent: is_maybe_absent(Some(held)), optional: read.optional };
        self.read_dict_key(held, member, subject, read).map(|ty| through.short_circuit(ty))
    }

    fn read_dict_key(&mut self, held: &Ty, member: &Expression, subject: &str, read: DictRead) -> Option<Option<Ty>> {
        let DictRead { within, optional } = read;
        let RecordsAmong { records, lists, no_fields } = records_among(held)?;
        let dicts = match &records {
            Some(records) => dict_members(records)?,
            None => Vec::new(),
        };
        // Each list's members, whether they may be absent, and its order.
        let listed: Vec<(Vec<(Rc<Ty>, DictShape)>, bool, CollectionOrder)> = lists
            .iter()
            .map(|list| {
                let of = collection_element_of(list)?;
                Some((dict_members(&of)?, is_maybe_absent(Some(&of)), collection_order_of(Some(list))))
            })
            .collect::<Option<_>>()?;
        let (key, member_steps, member_expression, member_optional) = match member {
            Expression::Property { property_type_id, .. } => (property_type_id.clone(), None, None, false),
            Expression::Traverse { alias_root: Some(root), steps, expression, optional } => (root.clone(), Some(steps.as_slice()), Some(&**expression), *optional),
            _ => return None,
        };
        let lacks = |shape: &DictShape| shape.as_ref().is_some_and(|s| !s.contains_key(&key));
        let every_record = || dicts.iter().chain(listed.iter().flat_map(|(of, _, _)| of.iter()));
        if within && every_record().all(|(_, shape)| lacks(shape)) {
            return None;
        }
        if is_maybe_absent(Some(held)) && !optional {
            crate::families::walks::report_read_through_absent(self, subject, &key);
        }
        // Refused for the member that has no fields, as off that value
        // alone, and read on off the records: one mistake, one diagnostic.
        if let Some((scalar, lists)) = no_fields {
            self.report_scalar_field_read(&ScalarFieldRead { root: subject.to_string(), field: key.clone(), scalar, lists, member: true });
        }
        // Read off each member of a union of records, as TypeScript reads
        // it: a member that lacks the key contributes absence, as a record
        // whose keys are not known does.
        let read_off = |(of, shape): &(Rc<Ty>, DictShape)| -> Option<Ty> {
            match shape {
                None => Some(maybe_absent((**of).clone())),
                Some(shape) => match shape.get(&key) {
                    None => Some(Ty::Absent),
                    Some(slot) => slot.clone(),
                },
            }
        };
        let read_all = |dicts: &[(Rc<Ty>, DictShape)]| -> Option<Ty> {
            match dicts {
                [one] => read_off(one),
                _ => value_union(&dicts.iter().map(read_off).collect::<Option<Vec<Ty>>>()?),
            }
        };
        let ty = if every_record().all(|(_, shape)| lacks(shape)) {
            let mut keys: Vec<String> = Vec::new();
            for key in every_record().filter_map(|(_, shape)| shape.as_ref()).flat_map(|shape| shape.keys()) {
                if !keys.contains(key) {
                    keys.push(key.clone());
                }
            }
            crate::families::values::unknown_dict_key(self, &key, &keys);
            None
        } else if listed.is_empty() {
            read_all(&dicts)
        } else {
            // A list of records answers a key read with a list of the key's
            // values, one for each member, as the run maps the read.
            let mut reads = if dicts.is_empty() { Vec::new() } else { vec![read_all(&dicts)] };
            for (of, member_absent, order) in &listed {
                reads.push(read_all(of).map(|read| list_of(if *member_absent { maybe_absent(read) } else { read }, *order)));
            }
            reads.into_iter().collect::<Option<Vec<Ty>>>().and_then(|reads| value_union(&reads))
        };
        let known: Option<Ty> = ty.as_ref().map(|ty| strip_absent(ty).clone());
        let nested = member_steps.is_some_and(|s| s.is_empty()) && known.as_ref().is_some_and(|k| records_among(k).is_some());
        let (Some(steps), Some(expression)) = (member_steps, member_expression) else { return Some(ty) };
        // Refused for what the member is, before whether it is there: `?.`
        // would not make the read one.
        if steps.is_empty()
            && let Some(next) = field_read_name(expression)
            && let Some((scalar, lists)) = ty.as_ref().and_then(fieldless)
        {
            let root = format!("{subject}.{}", crate::families::values::quote_name(&key));
            self.report_scalar_field_read(&ScalarFieldRead { root, field: next.to_string(), scalar, lists, member: false });
            return Some(None);
        }
        if nested && let Some(inner_ty) = &ty {
            let read = DictRead { within: true, optional: member_optional };
            if let Some(inner) = self.read_dict_member(inner_ty, expression, &format!("{subject}.{}", crate::families::values::quote_name(&key)), read) {
                return Some(inner);
            }
        }
        let hops = walk_hops(steps, expression);
        if !hops.is_empty()
            && let Some(inner) = ty.as_ref().filter(|inner| cannot_start_a_walk(inner))
        {
            crate::families::walks::report_walk_off_value(self, &format!("'{key}'"), inner, hops);
            return Some(None);
        }
        let mut ty = ty;
        let mut through = Through { maybe_absent: false, optional: member_optional };
        if steps.is_empty()
            && is_maybe_absent(ty.as_ref())
            && let Some(field) = field_read_name(expression)
        {
            if !member_optional {
                crate::families::walks::report_read_through_absent(self, &format!("{subject}.{}", crate::families::values::quote_name(&key)), field);
            }
            through.maybe_absent = true;
            ty = ty.map(|t| strip_absent(&t).clone());
        }
        let record = record_head_position(ty.as_ref());
        let destination = self.walk_steps(record, steps, false);
        let read = self.read_member_off(expression, destination.as_ref());
        Some(through.short_circuit(read))
    }

    /// A member of a read (`.x` of `j.x`, of `d.a.x`, of `-[:_resources]->.x`)
    /// is a field of where the read landed, never an expression of its own:
    /// inferred alone, a member is a bare name, and would be typed from
    /// whatever binding spells the same. With nowhere known it reads nothing.
    fn read_member_off(&mut self, member: &Expression, landed: Option<&Position>) -> Option<Ty> {
        landed.and_then(|landed| self.infer_at(member, Some(landed)))
    }

    // ── One node ──

    fn type_exact_at(&mut self, expr: &Expression, position: Option<&Position>) -> Option<Ty> {
        let reported_before = self.diagnostics.len();
        let (ty, operands) = self.type_node(expr, position);
        // An operation reads its operands' bases: only an argument check
        // judges a brand, and nothing an operator or a function makes of a
        // value keeps one.
        let operands: Vec<Option<Ty>> = operands.iter().map(|operand| operand.as_ref().map(unbranded)).collect();
        crate::families::values::observe(self, expr, position, &operands, ty.as_ref());
        // An operator is typed by its symbol alone (`+` makes a number), so
        // one refused for its operands has made no number: a refused value
        // has no type, and a place that judges it says nothing more.
        let refused = matches!(expr, Expression::Arithmetic { .. } | Expression::Negate { .. }) && self.diagnostics[reported_before..].iter().any(Diagnostic::is_error);
        if refused { None } else { ty }
    }

    /// One node's type, and its direct operands' types in source order.
    fn type_node(&mut self, expr: &Expression, position: Option<&Position>) -> (Option<Ty>, Vec<Option<Ty>>) {
        match expr {
            Expression::Static { value } => (
                match value {
                    StaticValue::String(_) => Some(Ty::Text),
                    StaticValue::Number(_) => Some(Ty::Number),
                    StaticValue::Bool(_) => Some(Ty::Boolean),
                    StaticValue::Null => Some(Ty::Absent),
                },
                Vec::new(),
            ),
            Expression::Property { property_type_id, field_only } => match position {
                None => {
                    self.bare_names.insert(key(expr), property_type_id.clone());
                    (self.bare_name_type(property_type_id), Vec::new())
                }
                // A bare name read against a record (a template's hole in a
                // hop's WHERE): binding first, field second, as the engine
                // reads it and as the bracket's own bare names are read.
                Some(_) if !field_only && (self.scalar_type(property_type_id).is_some() || self.env.name_in_scope(property_type_id)) => {
                    (self.scalar_type(property_type_id), Vec::new())
                }
                Some(_) => (self.read_property(position, property_type_id), Vec::new()),
            },
            Expression::Traverse { alias_root, steps, expression, optional } => {
                if let Some(read) = self.dict_member_read(alias_root.as_deref(), steps, expression, *optional) {
                    return (read, Vec::new());
                }
                // Said, and then read as it always was (as nothing).
                if let Some(read) = self.scalar_field_read(alias_root.as_deref(), steps, expression) {
                    self.report_scalar_field_read(&read);
                }
                if exists_subject(expr).is_some() {
                    return (Some(Ty::Boolean), Vec::new());
                }
                if let Some(root) = alias_root.as_deref()
                    && let Some((fields, maybe_absent)) = self.held_by_name(root)
                {
                    let held = HeldRead { spelled: format!("'{root}'"), subject: crate::families::values::quote_name(root), holder: None, held: &fields };
                    return (self.read_off_held(&held, Through { maybe_absent, optional: *optional }, steps, expression), Vec::new());
                }
                if let Some(root) = alias_root.as_deref()
                    && let hops = walk_hops(steps, expression)
                    && !hops.is_empty()
                    && self.root_type(root).is_none()
                    && let Some(ty) = self.scalar_type(root)
                    && cannot_start_a_walk(&ty)
                {
                    crate::families::walks::report_walk_off_value(self, &format!("'{root}'"), &ty, hops);
                    return (None, Vec::new());
                }
                let start = match alias_root {
                    Some(root) => self.walk_start(root),
                    None => position.cloned(),
                };
                if let (Some(root), None) = (alias_root, &start) {
                    self.report_undescribed_event(root);
                }
                self.report_walk_off_maybe_absent(alias_root.as_deref(), steps, expression, start.as_ref());
                let start = match (alias_root.as_deref(), start) {
                    (Some(root), Some(Position::MaybeEmpty(present))) if !optional && steps.is_empty() && let Some(field) = field_read_name(expression) => {
                        crate::families::walks::report_read_through_absent(self, &crate::families::values::quote_name(root), field);
                        // Read on as the record it is once there: one mistake, one diagnostic.
                        Some(*present)
                    }
                    (_, start) => start,
                };
                let observed_start = self.observed.as_ref().map(|_| start.as_ref().and_then(crate::story::instance_of));
                self.step_root = alias_root.as_deref().map(crate::families::names::spell_name);
                let destination = self.walk_steps(start, steps, false);
                if let (Some(start), false) = (observed_start, steps.is_empty()) {
                    let walked = crate::story::Walked {
                        root: alias_root.clone(),
                        from: None,
                        steps: steps.clone(),
                        landings: self.last_landings.iter().map(|l| l.as_ref().and_then(crate::story::landing_of)).collect(),
                        reads: std::iter::once(start).chain(self.last_landings.iter().map(|l| l.as_ref().and_then(crate::story::instance_of))).collect(),
                    };
                    if let Some(observed) = self.observed.as_mut() {
                        observed.paths.push(walked);
                    }
                }
                self.walk_orderings.insert(key(expr), (self.last_ordering, self.last_ordering_edge.clone()));
                if let Some(destination) = &destination {
                    self.walk_destinations.insert(key(expr), destination.clone());
                }
                let holds = if self.starts_at_one_record(alias_root.as_deref()) { self.last_holds } else { WalkHolds::Many };
                let order = self.last_ordering;
                if let (Some(root), Some(record)) = (alias_root.as_deref(), destination.as_ref())
                    && let Some(read) = self.read_off_record(steps.is_empty().then_some(root), record, expression, None)
                {
                    if steps.is_empty() {
                        // …off a name that holds records, of each.
                        let order = alias_root.as_deref().and_then(|root| self.records_held_by(root));
                        return (read.map(|ty| order.map_or(ty.clone(), |order| list_of(ty, order))), Vec::new());
                    }
                    // A read past a record the landing holds is the walk's
                    // too: a list of it, or it where the walk may hold none.
                    if read.is_some() && holds == WalkHolds::OneOrZero && !optional {
                        crate::families::walks::report_walk_deep_read_absent(self, walk_spelling(alias_root.as_deref(), steps).as_deref(), &dot_chain(expression).unwrap_or_default().join("."));
                        return (read, Vec::new());
                    }
                    return (read.map(|ty| holds.of(ty, order)), Vec::new());
                }
                if !steps.is_empty() {
                    self.walk_holds.insert(key(expr), holds);
                }
                if !steps.is_empty() && is_position_terminal(expression) {
                    return (Some(holds.of(Ty::record(destination), order)), Vec::new());
                }
                // `exists(a-[:E]->)`, `a.F`: the walk or the read is off the name.
                if steps.is_empty() {
                    self.step_root = alias_root.as_deref().map(crate::families::names::spell_name);
                }
                let typed = self.read_member_off(expression, destination.as_ref());
                self.step_root = None;
                // A field read off a walk is what the walk is, of the field:
                // a list of it, the field that may be absent (read with `?.`),
                // or the field.
                if !steps.is_empty()
                    && let Some(field) = walked_field(expression)
                {
                    if holds == WalkHolds::OneOrZero && !optional {
                        crate::families::walks::report_walk_read_absent(self, walk_spelling(alias_root.as_deref(), steps).as_deref(), field);
                        // Read on as the field once the record is there, as a
                        // name that may hold none is: one mistake, one diagnostic.
                        return (typed, Vec::new());
                    }
                    return (typed.map(|t| holds.of(t, order)), Vec::new());
                }
                // A field read off a name that holds records (`lair.Title`,
                // `lair` a walk's records) is the field of each, in their order.
                if let (Some(order), Some(_)) = (alias_root.as_deref().and_then(|root| self.records_held_by(root)), walked_field(expression)) {
                    return (typed.map(|t| list_of(t, order)), Vec::new());
                }
                (typed, Vec::new())
            }
            Expression::ResourceTraverse { expression, .. } => {
                self.read_member_off(expression, None);
                (None, Vec::new())
            }
            Expression::Exists { steps, where_ } => {
                // A hop under `exists` is a fetch like any other walk's.
                let observed_start = self.observed.as_ref().map(|_| position.and_then(crate::story::instance_of));
                let destination = self.walk_steps(position.cloned(), steps, false);
                if let (Some(start), false) = (observed_start, steps.is_empty()) {
                    let reads = std::iter::once(start).chain(self.last_landings.iter().map(|l| l.as_ref().and_then(crate::story::instance_of))).collect();
                    if let Some(observed) = self.observed.as_mut() {
                        observed.reads.push(reads);
                    }
                }
                if let Some(where_) = where_ {
                    let condition = self.infer_at(where_, destination.as_ref());
                    crate::families::values::refuse_list_condition(self, where_, condition.as_ref());
                }
                (Some(Ty::Boolean), Vec::new())
            }
            Expression::List { elements } => {
                let tuple = self.list_literal_type(elements, position);
                (Some(tuple), Vec::new())
            }
            Expression::Object { entries } => (self.object_literal_type(entries, position), Vec::new()),
            Expression::Concat { parts } => {
                let operands: Vec<Option<Ty>> = parts.iter().map(|p| self.infer_at(p, position)).collect();
                (Some(Ty::Text), operands)
            }
            Expression::Arithmetic { left, right, .. } => {
                let operands = vec![self.infer_at(left, position), self.infer_at(right, position)];
                (Some(Ty::Number), operands)
            }
            Expression::Compare { op, left, right } => {
                let literals = if is_plain_read(left) { compared_literals(*op, right) } else { None };
                let outer = std::mem::replace(&mut self.compared_with, literals);
                let read = self.infer_at(left, position);
                self.compared_with = outer;
                let operands = vec![read, self.infer_at(right, position)];
                (Some(Ty::Boolean), operands)
            }
            Expression::Logical { op, operands } => {
                self.infer_logical(*op, operands, position);
                let types = operands.iter().map(|o| self.read_types.get(&key(o)).cloned().flatten()).collect();
                (Some(Ty::Boolean), types)
            }
            Expression::Not { expression } => {
                let operand = self.infer_at(expression, position);
                (Some(Ty::Boolean), vec![operand])
            }
            Expression::Negate { expression } => {
                let operand = self.infer_at(expression, position);
                (Some(Ty::Number), vec![operand])
            }
            Expression::Conditional { condition, then, else_ } => {
                let condition_ty = self.infer_at(condition, position);
                let proofs = {
                    let mut type_of = |o: &Expression| self.infer_at(o, position);
                    condition_proofs(condition, &mut type_of)
                };
                let then_ty = self.with_presence(&proofs, position, |t, narrowed| t.infer_at(then, narrowed));
                // …and its ELSE by what a false condition proves, as TS
                // narrows `x == null ? a : x.b`: each arm before they join.
                let else_proofs = {
                    let mut type_of = |o: &Expression| self.infer_at(o, position);
                    negative_condition_proofs(condition, &mut type_of)
                };
                let else_ty = self.with_presence(&else_proofs, position, |t, narrowed| t.infer_at(else_, narrowed));
                // Choosing is an operation: `c ? e : f` is unbranded, as a
                // function's answer is.
                let (then_ty, else_ty) = (then_ty.as_ref().map(unbranded), else_ty.as_ref().map(unbranded));
                // A closure is not data: IF chooses
                // between values, never between closures.
                if self.refuse_closure_operands(&[(then, then_ty.as_ref()), (else_, else_ty.as_ref())], expr, &format!("chosen by {}", spell_word("IF … THEN … ELSE … END"))) {
                    return (None, vec![condition_ty, then_ty, else_ty]);
                }
                if crate::families::values::refuse_list_or_null_choice(self, &[then_ty.as_ref(), else_ty.as_ref()]) {
                    return (None, vec![condition_ty, then_ty, else_ty]);
                }
                (joined_arms(then_ty.as_ref(), else_ty.as_ref()), vec![condition_ty, then_ty, else_ty])
            }
            Expression::At { expression, index } => {
                let inner = self.infer_exact_at(expression, position).as_ref().map(unbranded);
                let index_ty = self.infer_at(index, position);
                if crate::families::values::refuse_record_key(self, expression, index, index_ty.as_ref())
                    || crate::families::values::refuse_record_index(self, inner.as_ref(), index_ty.as_ref())
                {
                    return (None, vec![inner, index_ty]);
                }
                (self.at_type(inner.as_ref(), index, index_ty.as_ref()), vec![inner, index_ty])
            }
            Expression::Field { expression: answer, field, optional } => {
                let inner = self.infer_at(answer, position);
                (self.read_answer_field(answer, inner.as_ref(), field, *optional), vec![inner])
            }
            Expression::Aggregate { fn_, expression, .. } => {
                if *fn_ == AggregationFunction::Llm {
                    self.observe_builtin("LLM_AGG");
                }
                let inner = self.infer_at(expression, position).as_ref().map(unbranded);
                (self.aggregate_type(*fn_, inner.as_ref(), expression), vec![inner])
            }
            Expression::Llm { prompt_expression, .. } => {
                self.observe_builtin("AI");
                let prompt = prompt_expression.as_ref().map(|p| self.infer_at(p, position));
                (None, prompt.into_iter().collect())
            }
            Expression::Function { fn_, args } => {
                if let Some(spec) = self.env.plugin(fn_) {
                    // A plugin's argument keeps its brand: only an operation drops one.
                    let types: Vec<Option<Ty>> = args.iter().map(|a| self.call_argument(a, position)).collect();
                    let ty = crate::families::plugin_calls::type_plugin_call(self, (fn_, &spec), (args, &types), position);
                    return (ty, types);
                }
                if let Some(function) = self.env.declared_function(fn_) {
                    let types: Vec<Option<Ty>> = args.iter().map(|a| self.call_argument(a, position)).collect();
                    let ty = crate::families::plugin_calls::type_function_call(self, (fn_, &function), (args, &types), position);
                    return (ty, types);
                }
                let options = crate::families::extraction::options_contract(fn_);
                let declared = self.env.declares_function(fn_);
                let types: Vec<Option<Ty>> = args
                    .iter()
                    .enumerate()
                    .map(|(i, a)| match options {
                        Some(contract) if contract.index == i => crate::families::extraction::type_options_map(self, a, contract, position),
                        _ if declared => self.call_argument(a, position),
                        _ => self.infer_at(a, position),
                    })
                    .map(|ty| ty.as_ref().map(unbranded))
                    .collect();
                self.observe_builtin(fn_);
                crate::families::values::observe_call(self, fn_, args, position);
                crate::families::extraction::observe_function(self, fn_);
                if crate::families::calls::check_call_operands(self, expr, fn_, args, &types) {
                    return (None, types);
                }
                // A fallback that is refused answers no type: what is made of
                // the list it never replaces is not a second fault.
                if fn_ == "coalesce" && crate::families::values::refuse_dead_fallback(self, args, &types) {
                    return (None, types);
                }
                let ty = if fn_ == "coalesce" {
                    // `[]` widens to nothing (no member says what its list
                    // holds), so it joins `coalesce` as written: `coalesce(t,
                    // [])` is text or an empty list, as TypeScript types `t
                    // ?? []`, and `coalesce(tags, [])` a list of text.
                    let joined: Vec<Option<Ty>> =
                        types.iter().zip(args).map(|(ty, a)| ty.clone().or_else(|| self.exact_types.get(&key(a)).cloned().flatten())).collect();
                    self.function_type(fn_, &joined)
                } else if super::list_functions::takes_pairs(fn_) {
                    // Pairs written in place are read as written, each a
                    // pair, as TypeScript types a literal handed to a
                    // parameter of pairs; widened, each is a list of what
                    // either place holds.
                    let as_written: Vec<Option<Ty>> = types
                        .iter()
                        .zip(args)
                        .enumerate()
                        .map(|(i, (ty, a))| if i == 0 { self.exact_types.get(&key(a)).cloned().flatten().or_else(|| ty.clone()) } else { ty.clone() })
                        .collect();
                    self.function_type(fn_, &as_written)
                } else {
                    self.function_type(fn_, &types)
                };
                crate::families::calls::check_stdlib_args(self, fn_, args, &types);
                (ty, types)
            }
            Expression::KgExists { params, .. } | Expression::KgValue { params, .. } => {
                self.observe_builtin(if matches!(expr, Expression::KgExists { .. }) { "KG_EXISTS" } else { "KG_VALUE" });
                let types: Vec<Option<Ty>> = params.iter().map(|p| self.infer_at(p, position)).collect();
                (matches!(expr, Expression::KgExists { .. }).then_some(Ty::Boolean), types)
            }
            Expression::Meta { key: meta } => {
                if matches!(meta.as_str(), "current_date" | "current_timestamp")
                    && let Some(observed) = self.observed.as_mut()
                {
                    observed.now = true;
                }
                crate::families::walks::observe_meta(self, meta);
                (movement_meta_key_type(meta), Vec::new())
            }
            Expression::EdgeProperty { property_type_id, field_only } => {
                // Binding first, field second: the engine's order (typing.ts).
                // A hop's alias read is only ever the field. A bare name no
                // variable binds, where the hop's type is known not to carry
                // it, is one unknown name.
                let name = property_type_id;
                if !field_only && let Some(bound) = self.scalar_type(name) {
                    return (Some(bound), Vec::new());
                }
                let in_scope = !field_only && self.env.name_in_scope(name);
                let carries = instance_of_ref(position).is_some_and(|i| i.schema.edges_carry_properties == Some(true));
                // (`POSITION_SENTINEL` is the records themselves, no name at all.)
                let bare = !field_only && !in_scope && name != super::narrowing::POSITION_SENTINEL;
                let fields = if bare && !carries { closed_fields_of(position) } else { None };
                let unknown = fields.as_ref().is_some_and(|f| !f.contains(name));
                if bare {
                    let was = self.bare_walk_names.get(name).copied().unwrap_or(true);
                    self.bare_walk_names.insert(name.clone(), was && unknown);
                }
                if let (true, Some(position), Some(fields)) = (unknown, position, &fields) {
                    self.report_unknown_walk_name(position, name, fields);
                    return (None, Vec::new());
                }
                if let Some(declared) = lookup_property_type(position, name) {
                    if let Some(position) = position {
                        crate::families::walks::report_meaning_changed(self, position, name);
                    }
                    return (Some(declared), Vec::new());
                }
                if in_scope || carries {
                    return (None, Vec::new());
                }
                (self.read_property(position, name), Vec::new())
            }
            Expression::AliasRef { name } => {
                self.bare_names.insert(key(expr), name.clone());
                (self.bare_name_type(name), Vec::new())
            }
            Expression::ExtractValue { .. } => {
                self.observe_builtin("EXTRACT_VALUE");
                (None, Vec::new())
            }
            Expression::ParentResult { .. }
            | Expression::ActionResult { .. }
            | Expression::Resource { .. }
            | Expression::LinkedObject { .. } => (None, Vec::new()),
        }
    }

    /// `absorbBuiltinEffects`: what calling the built-in `function` does
    /// (its table entry, in any letter case), into what the typing observed.
    fn observe_builtin(&mut self, function: &str) {
        let Some(observed) = self.observed.as_mut() else { return };
        let Some(builtin) = super::stdlib::builtin_under(&function.to_ascii_uppercase()) else { return };
        let effects = builtin.effects;
        observed.ai |= effects.ai;
        observed.now |= effects.now;
        observed.sources.extend(effects.reads.iter().map(|source| (*source).to_string()));
    }

    /// `reportUnknownWalkName`: the unknown name in a hop's WHERE or
    /// ORDER BY — no variable binds it and the hop's type (`fields`, every
    /// one it carries) does not carry it.
    fn report_unknown_walk_name(&mut self, position: &Position, name: &str, fields: &[String]) {
        let scope: Vec<String> = self.env.value_names_in_scope().into_iter().filter(|n| !fields.contains(n)).collect();
        let candidates: Vec<String> = fields.iter().cloned().chain(scope).collect();
        let hint = match crate::meta::closest_by_edit_distance(name, &candidates) {
            None => String::new(),
            Some(closest) if fields.iter().any(|f| f == closest) => format!(" — did you mean the field '{closest}', read through the hop's alias?"),
            Some(closest) => format!(" — did you mean '{closest}'?"),
        };
        self.report(
            codes::NAME_UNRESOLVED,
            format!(
                "Unknown name '{name}' — no variable in scope is called that, and {} has no such field (a bare name inside a walk's brackets is a variable from outside the walk; a field is read through the hop's alias){hint}",
                describe_position(position)
            ),
        );
    }

    /// `AT(x, i)`: a dict's key, a tuple's slot, a list's member.
    fn at_type(&mut self, inner: Option<&Ty>, index: &Expression, index_ty: Option<&Ty>) -> Option<Ty> {
        let inner = inner?;
        let shape = strip_absent(inner);
        if let Ty::Dict { of, shape: keys } = shape {
            crate::families::values::require_dict_key(self, index_ty, "looked up in a dict");
            let literal = index.as_static_text();
            let (Some(keys), Some(literal)) = (keys, literal) else { return Some(maybe_absent((**of).clone())) };
            let Some(slot) = keys.get(literal) else {
                let known: Vec<String> = keys.keys().cloned().collect();
                crate::families::values::unknown_dict_key(self, literal, &known);
                return None;
            };
            return if is_maybe_absent(Some(inner)) { maybe_absent_opt(slot.clone()) } else { slot.clone() };
        }
        match shape {
            Ty::Tuple { of, rest } => tuple_slot_type(of, rest.as_ref(), literal_index(index)),
            Ty::List { of, .. } => Some(maybe_absent((**of).clone())),
            other => Some(maybe_absent(other.clone())),
        }
    }

    fn aggregate_type(&mut self, function: AggregationFunction, inner: Option<&Ty>, operand: &Expression) -> Option<Ty> {
        use AggregationFunction as F;
        let element = inner.map(unwrap_list);
        match function {
            F::Count | F::Sum | F::Avg => Some(Ty::Number),
            F::Join => Some(Ty::Text),
            // Around a walk that holds one record, or none, the walk's own type.
            F::First | F::Last | F::Only if self.walk_holds_of(operand).is_some_and(|holds| holds != WalkHolds::Many) => inner.cloned(),
            F::Min | F::Max | F::First | F::Last | F::Only => element.map(maybe_absent),
            F::Collect => {
                let order = self.collection_order(operand, inner);
                element.map(|e| list_of(e, order))
            }
            // `SORT` hands the members back in order; the values family judges its key.
            F::Sort => element.map(|e| list_of(e, CollectionOrder::Ordered)),
            F::Llm => None,
        }
    }

    /// `collectionOrdering`, the part typing needs: a walk's order is its
    /// last hop's; a value's is its list's.
    fn collection_order(&self, operand: &Expression, ty: Option<&Ty>) -> CollectionOrder {
        if matches!(operand, Expression::Traverse { steps, .. } if !steps.is_empty()) {
            return self.last_ordering;
        }
        collection_order_of(ty)
    }

    /// A call's result type; its rules ran as it was typed.
    fn function_type(&mut self, function: &str, args: &[Option<Ty>]) -> Option<Ty> {
        if let Some(answer) = super::list_functions::answer_type(function, args) {
            return answer;
        }
        match function {
            "file" => return Some(Ty::File),
            "read" => return crate::families::extraction::type_read_call(self, args),
            "chunks" => return Some(crate::families::extraction::type_chunks_call(self, args)),
            "coalesce" => return coalesce_type_with(args, |kinds, old| self.joined_records(kinds, old)),
            "multi" => return multi_type(args),
            "dict.keys" | "dict.values" | "dict.entries" => return dict_view_type(function, args.first().and_then(Option::as_ref)),
            "list.distinct" => return distinct_type(args.first().and_then(Option::as_ref)),
            // The members themselves, now in an order, as `sort` answers them.
            _ if movement_parser::surface::table::is_typed_sort(function) => {
                return args.first().and_then(Option::as_ref).map(|list| list_of(unwrap_list(list), CollectionOrder::Ordered));
            }
            _ => {}
        }
        // `Number.parse` answers nothing for text that is no number.
        if function == "number" {
            return bare_coercer_returns(function).map(maybe_absent);
        }
        let builtin = stdlib_function_by_id(function).or_else(|| super::stdlib::builtin_under(&function.to_ascii_uppercase()))?;
        let declared = bare_coercer_returns(function).or_else(|| builtin.returns.ty())?;
        Some(if answer_may_be_absent(builtin, args) { maybe_absent(declared) } else { declared })
    }

    fn list_literal_type(&mut self, elements: &[ListElement], position: Option<&Position>) -> Ty {
        enum Part {
            Slot(Option<Ty>),
            Run(Option<Ty>),
        }
        let mut parts: Vec<Part> = Vec::new();
        let mut unordered = false;
        for element in elements {
            match element {
                ListElement::Expression(e) => {
                    let slot = self.infer_exact_at(e, position);
                    self.refuse_closure_as_data(e, slot.as_ref(), "a list's element is");
                    parts.push(Part::Slot(slot));
                }
                ListElement::Spread(spread) => {
                    let spread_parts = self.spread_parts(&spread.expression, position);
                    unordered |= self.spread_ordering(&spread.expression, position) == CollectionOrder::Unordered;
                    let held: Vec<Ty> = spread_parts.iter().filter_map(|(_, ty)| ty.clone()).collect();
                    self.refuse_closure_as_data(&spread.expression, value_union(&held).as_ref(), "a spread into a list holds");
                    parts.extend(spread_parts.into_iter().map(|(run, ty)| if run { Part::Run(ty) } else { Part::Slot(ty) }));
                }
            }
        }
        let slots_of = |run: &[Part]| -> Vec<Option<Ty>> {
            run.iter()
                .map(|p| match p {
                    Part::Slot(t) | Part::Run(t) => t.clone(),
                })
                .collect()
        };
        // A spread keeps the order of what it splices in: members in no order
        // leave no position meaning anything, so the list is one in no order.
        if unordered && let Some(Ty::List { of, .. }) = tuple_as_list(&slots_of(&parts), None) {
            return Ty::List { of, unordered: true };
        }
        let Some(first_run) = parts.iter().position(|p| matches!(p, Part::Run(_))) else {
            return Ty::Tuple { of: Rc::new(slots_of(&parts)), rest: None };
        };
        let prefix = slots_of(&parts[..first_run]);
        let tail = &parts[first_run + 1..];
        if tail.iter().all(|p| matches!(p, Part::Slot(_))) {
            let run = match &parts[first_run] {
                Part::Run(t) | Part::Slot(t) => t.clone(),
            };
            let at = prefix.len();
            let mut of = prefix;
            of.extend(slots_of(tail));
            return Ty::Tuple { of: Rc::new(of), rest: Some(TupleRest { at, of: run.map(Rc::new) }) };
        }
        let folded = match tuple_as_list(&slots_of(&parts[first_run..]), None) {
            Some(Ty::List { of, .. }) => Some(of),
            _ => None,
        };
        let at = prefix.len();
        Ty::Tuple { of: Rc::new(prefix), rest: Some(TupleRest { at, of: folded }) }
    }

    /// `spreadParts`, the typing half: `(is_run, type)` for each part a
    /// `...x` in a list contributes. The values family reports a spread of
    /// what is no list.
    fn spread_parts(&mut self, expr: &Expression, position: Option<&Position>) -> Vec<(bool, Option<Ty>)> {
        let Some(spread) = self.infer_exact_at(expr, position) else { return vec![(true, None)] };
        crate::families::values::list_spread(self, &spread);
        match strip_absent(&spread) {
            Ty::Tuple { of, rest } => {
                let mut parts: Vec<(bool, Option<Ty>)> = of.iter().map(|s| (false, s.clone())).collect();
                if let Some(rest) = rest {
                    parts.insert(rest.at.min(parts.len()), (true, rest.of.as_deref().cloned()));
                }
                parts
            }
            Ty::List { of, .. } => vec![(true, Some((**of).clone()))],
            present @ Ty::Union(_) => vec![(true, collection_element_of(present))],
            _ => vec![(true, None)],
        }
    }

    /// The order a spread's members come in, once the spread is typed: a walk's
    /// own, a block's answers held on a name, or the order its type carries.
    fn spread_ordering(&self, expr: &Expression, position: Option<&Position>) -> CollectionOrder {
        if let Some((order, _)) = self.walk_ordering_of(expr) {
            return *order;
        }
        if position.is_none()
            && let Some(order) = super::narrowing::bare_name(expr).and_then(|n| self.env.plural_order_of(n))
        {
            return order;
        }
        collection_order_of(self.exact_type_of(expr).and_then(Option::as_ref))
    }

    /// `None` where a spread could not be typed: the TypeScript types more of
    /// what a program binds than this core yet does, so an untyped spread
    /// leaves the map untyped here rather than one whose keys nobody named.
    fn object_literal_type(&mut self, members: &[ObjectMember], position: Option<&Position>) -> Option<Ty> {
        let mut shape: IndexMap<String, Option<Ty>> = IndexMap::new();
        // Keys a written entry gave, until something overwrites them.
        let mut written: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut read_types: Vec<Option<Ty>> = Vec::new();
        let mut keys_named = true;
        let mut untyped_spread = false;
        for member in members {
            match member {
                ObjectMember::Entry { key: name, value } => {
                    let exact = self.infer_exact_at(value, position);
                    self.refuse_closure_as_data(value, exact.as_ref(), &format!("'{name}' holds"));
                    read_types.push(widen_tuples_joining(exact.clone()));
                    shape.insert(name.clone(), exact);
                    written.insert(name.clone());
                }
                ObjectMember::Spread(spread) => {
                    let Some(held) = self.infer_exact_at(&spread.expression, position) else {
                        untyped_spread = true;
                        continue;
                    };
                    let copied = match strip_absent(&held) {
                        Ty::Dict { shape: Some(keys), .. } => value_union(&keys.values().flatten().cloned().collect::<Vec<_>>()),
                        Ty::Dict { of, shape: None } => Some((**of).clone()),
                        _ => None,
                    };
                    self.refuse_closure_as_data(&spread.expression, copied.as_ref(), "a spread into a map holds");
                    let may_be_absent = is_maybe_absent(Some(&held));
                    let keys: Option<IndexMap<String, Option<Ty>>> = match strip_absent(&held) {
                        Ty::Json => {
                            keys_named = false;
                            read_types.push(Some(Ty::Json));
                            continue;
                        }
                        Ty::Dict { shape: Some(keys), .. } => Some(keys.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
                        Ty::Dict { of, shape: None } => {
                            keys_named = false;
                            read_types.push(Some((**of).clone()));
                            continue;
                        }
                        Ty::Record(Some(record)) if crate::families::records::holds_spelled_fields(self, Some(record), "copies its fields into a map with '...'") => {
                            super::position::record_field_types(record)
                        }
                        // A record held as a value is a plain object type: its typed fields copy
                        // as a map with known keys does. It has no edges to copy.
                        Ty::HeldRecord(held) => super::position::record_field_types(&held.position),
                        present => {
                            crate::families::values::map_spread_not_keyed(self, present);
                            keys_named = false;
                            read_types.push(None);
                            continue;
                        }
                    };
                    let Some(keys) = keys else {
                        keys_named = false;
                        read_types.push(Some(Ty::Json));
                        continue;
                    };
                    for (name, ty) in keys {
                        let earlier = shape.get(&name).cloned();
                        let next = if !may_be_absent {
                            if written.contains(&name) {
                                crate::families::values::map_key_overwritten(self, &name);
                            }
                            ty
                        } else {
                            match earlier {
                                None => ty.map(maybe_absent),
                                Some(earlier) => match (earlier, ty) {
                                    (Some(e), Some(t)) => value_union(&[e, t]),
                                    _ => None,
                                },
                            }
                        };
                        written.remove(&name);
                        shape.insert(name, next.clone());
                        read_types.push(widen_tuples_joining(next));
                    }
                }
            }
        }
        if untyped_spread {
            return None;
        }
        // Compared in place, not cloned: a type is the same as itself whatever
        // kind it is (`sameStartingPoint`'s identity), as a write's handle is.
        let first = read_types.first().and_then(Option::as_ref);
        let agree = first.is_some_and(|f| read_types.iter().all(|t| t.as_ref().is_some_and(|t| field_type_equals(t, f))));
        let first = first.cloned();
        let of = match (&first, agree) {
            (Some(first), true) => {
                if read_types.iter().any(|t| is_maybe_absent(t.as_ref())) {
                    maybe_absent(first.clone())
                } else {
                    first.clone()
                }
            }
            _ => Ty::Json,
        };
        let shape: Option<movement_parser::catalog::types::JsMap<Option<Ty>>> = keys_named.then(|| shape.into_iter().collect());
        Some(Ty::Dict { of: Rc::new(of), shape: shape.map(Rc::new) })
    }

    // ── What a choice may hold ──

    /// `mayHoldType`: what a value may hold where its type cannot say — the
    /// mixed record/value case of a `COALESCE` or an `IF`. Read after `infer`.
    pub fn may_hold_type(&self, expr: &Expression) -> Option<Ty> {
        match expr {
            Expression::Conditional { then, else_, .. } => arms_union(&[self.may_hold_type(then), self.may_hold_type(else_)]),
            Expression::Function { fn_, args } if fn_ == "coalesce" => self.may_hold_coalesced(args),
            Expression::Function { fn_, args } if fn_ == "multi" => {
                arms_union(&args.iter().map(|a| self.multi_member_type(a)).collect::<Vec<_>>()).map(|m| list_of(m, CollectionOrder::Ordered))
            }
            Expression::At { expression, .. } => self.may_hold_picked(expr, expression),
            Expression::Aggregate { fn_: AggregationFunction::First | AggregationFunction::Last | AggregationFunction::Only, expression, .. } => {
                self.may_hold_picked(expr, expression)
            }
            Expression::Object { entries } => {
                if entries.iter().any(|e| matches!(e, ObjectMember::Spread(_))) {
                    return self.exact_types.get(&key(expr)).cloned().flatten();
                }
                let shape = entries
                    .iter()
                    .filter_map(|e| match e {
                        ObjectMember::Entry { key: name, value } => Some((name.clone(), self.may_hold_type(value))),
                        ObjectMember::Spread(_) => None,
                    })
                    .collect();
                Some(Ty::Dict { of: Rc::new(Ty::Json), shape: Some(Rc::new(shape)) })
            }
            Expression::List { elements } => {
                let mut slots = Vec::new();
                for element in elements {
                    match element {
                        ListElement::Spread(_) => return self.exact_types.get(&key(expr)).cloned().flatten(),
                        ListElement::Expression(e) => slots.push(self.may_hold_type(e)),
                    }
                }
                Some(Ty::Tuple { of: Rc::new(slots), rest: None })
            }
            _ => {
                let held = self.bare_names.get(&key(expr)).and_then(|name| self.env.resolve_may_hold(name));
                held.or_else(|| self.exact_types.get(&key(expr)).cloned().flatten())
            }
        }
    }

    /// What `a ?? b ?? …` may hold, by the rule its type follows: the
    /// arguments a run reaches (the first one always there is the last), and
    /// none of them absent where one after them never arrives (`o ?? fail(…)`).
    fn may_hold_coalesced(&self, args: &[Expression]) -> Option<Ty> {
        let mut held = Vec::new();
        for arg in args {
            let ty = self.exact_types.get(&key(arg)).cloned().flatten();
            if matches!(ty, Some(Ty::Never)) {
                let present = held.iter().map(|h: &Option<Ty>| h.as_ref().map(|t| strip_absent(t).clone()).filter(|t| !matches!(t, Ty::Absent)));
                return arms_union(&present.collect::<Vec<_>>());
            }
            held.push(self.may_hold_type(arg));
            if ty.as_ref().is_some_and(|t| !matches!(t, Ty::Absent) && !is_maybe_absent(Some(t))) {
                break;
            }
        }
        arms_union(&held)
    }

    fn may_hold_picked(&self, expr: &Expression, operand: &Expression) -> Option<Ty> {
        if let Some(Some(exact)) = self.exact_types.get(&key(expr)) {
            return Some(exact.clone());
        }
        if let Expression::At { expression, index } = expr
            && let Some(index) = literal_index(index)
            && let Some(held) = self.may_hold_type(expression)
            && let Ty::Tuple { of, rest } = strip_absent(&held)
        {
            return tuple_slot_type(of, rest.as_ref(), Some(index));
        }
        let picked = self.multi_member_type(operand)?;
        arms_union(&[Some(picked), None])
    }

    /// `handleHeldBy`: the first record or file the value of `expr` holds
    /// that `walk` does not accept, read off the expression's structure
    /// where its type says less (a choice's arms, a `COALESCE`, a `MULTI`,
    /// a pick of one member). Asked after `expr` is typed.
    pub fn handle_held_by(&self, expr: &Expression, walk: &HeldWalk) -> Option<HeldHandle> {
        let exact = |e: &Expression| self.exact_types.get(&key(e)).cloned().flatten();
        match expr {
            Expression::Object { entries } => entries.iter().find_map(|entry| match entry {
                ObjectMember::Spread(spread) => self.handle_spread_by(&spread.expression, walk),
                ObjectMember::Entry { key: name, value } => self.handle_held_by(value, &walk.into(HeldStep::Key(name.clone()))),
            }),
            Expression::List { elements } => {
                // A member's place is fixed until the first spread: past it, a
                // slot is wherever the run before it ended.
                let mut numbered = true;
                for (index, element) in elements.iter().enumerate() {
                    let held = match element {
                        ListElement::Spread(spread) => {
                            numbered = false;
                            handle_among_members(exact(&spread.expression).as_ref(), walk, |_| HeldStep::Member)
                        }
                        ListElement::Expression(e) => {
                            self.handle_held_by(e, &walk.into(if numbered { HeldStep::Slot(index) } else { HeldStep::Member }))
                        }
                    };
                    if held.is_some() {
                        return held;
                    }
                }
                None
            }
            Expression::Conditional { then, else_, .. } => self.handle_in_arms([&**then, &**else_], walk),
            // `COALESCE` hands back one of its arguments as it is, and `MULTI`
            // each present one as a member of the list it builds.
            Expression::Function { fn_, args } if fn_ == "coalesce" => self.handle_in_arms(args.iter(), walk),
            Expression::Function { fn_, args } if fn_ == "multi" => args.iter().find_map(|arg| self.handle_among_multi_members(arg, walk)),
            // `AT` picks one member of what it reads, or reads a value that is
            // no collection as itself.
            Expression::At { expression, index } => handle_within(exact(expr).as_ref(), walk).or_else(|| {
                // A literal index over what a tuple may hold (a receipt's arms)
                // reads its own slot, not any member.
                let slot = literal_index(index).and_then(|index| match self.may_hold_type(expression).as_ref().map(strip_absent) {
                    Some(Ty::Tuple { of, rest }) => Some(tuple_slot_type(of, rest.as_ref(), Some(index))),
                    _ => None,
                });
                match slot {
                    Some(slot) => handle_within(slot.as_ref(), walk),
                    None => self.handle_picked_from(expression, walk),
                }
            }),
            Expression::Aggregate { fn_, expression, .. } => {
                let within = handle_within(exact(expr).as_ref(), walk);
                if matches!(fn_, AggregationFunction::First | AggregationFunction::Last | AggregationFunction::Only) {
                    within.or_else(|| self.handle_picked_from(expression, walk))
                } else {
                    within
                }
            }
            _ => handle_within(exact(expr).as_ref(), walk).or_else(|| {
                let name = self.bare_names.get(&key(expr))?;
                handle_within(self.env.resolve_may_hold(name).as_ref(), walk)
            }),
        }
    }

    /// `handlePickedFrom`: what a read picking one member of `operand` may
    /// hand back — one level down in it, or the operand itself.
    fn handle_picked_from(&self, operand: &Expression, walk: &HeldWalk) -> Option<HeldHandle> {
        let within = self.handle_held_by(operand, &HeldWalk { steps: Vec::new(), ..walk.clone() })?;
        let mut steps = walk.steps.clone();
        steps.extend(within.steps.iter().skip(1).cloned());
        Some(HeldHandle { steps, may: true, ..within })
    }

    /// `handleInArms`: the first handle any arm holds; the value only may hold it.
    fn handle_in_arms<'e>(&self, arms: impl IntoIterator<Item = &'e Expression>, walk: &HeldWalk) -> Option<HeldHandle> {
        arms.into_iter().find_map(|arm| self.handle_held_by(arm, walk)).map(|held| HeldHandle { may: true, ..held })
    }

    /// `handleAmongMultiMembers`: a list argument's members, spliced in, or
    /// the value itself as one member.
    fn handle_among_multi_members(&self, arg: &Expression, walk: &HeldWalk) -> Option<HeldHandle> {
        let exact = |e: &Expression| self.exact_types.get(&key(e)).cloned().flatten();
        match arg {
            Expression::List { elements } => elements.iter().find_map(|element| match element {
                ListElement::Spread(spread) => handle_among_members(exact(&spread.expression).as_ref(), walk, |_| HeldStep::Member),
                ListElement::Expression(e) => self.handle_held_by(e, &walk.into(HeldStep::Member)),
            }),
            _ if exact(arg).as_ref().is_some_and(|ty| matches!(strip_absent(ty), Ty::List { .. } | Ty::Tuple { .. })) => {
                handle_among_members(exact(arg).as_ref(), walk, |_| HeldStep::Member)
            }
            _ => self.handle_held_by(arg, &walk.into(HeldStep::Member)),
        }
    }

    /// `handleSpreadBy`: what a `...` spread of `expr` would copy.
    fn handle_spread_by(&self, expr: &Expression, walk: &HeldWalk) -> Option<HeldHandle> {
        if let Expression::Conditional { then, else_, .. } = expr {
            let held = self.handle_spread_by(then, walk).or_else(|| self.handle_spread_by(else_, walk))?;
            return Some(HeldHandle { may: true, ..held });
        }
        handle_spread_of(self.exact_types.get(&key(expr)).cloned().flatten().as_ref(), walk)
    }

    fn multi_member_type(&self, arg: &Expression) -> Option<Ty> {
        let ty = self.may_hold_type(arg)?;
        match strip_absent(&ty) {
            Ty::List { of, .. } => Some((**of).clone()),
            Ty::Tuple { of, rest } => {
                let mut arms = of.to_vec();
                arms.push(rest.as_ref().and_then(|r| r.of.as_deref().cloned()));
                arms_union(&arms)
            }
            _ => Some(ty),
        }
    }
}

/// `literalIndex`: an integer literal.
pub fn literal_index(expr: &Expression) -> Option<i64> {
    match expr {
        Expression::Static { value: StaticValue::Number(n) } if n.0.fract() == 0.0 && n.0.is_finite() => Some(n.0 as i64),
        _ => None,
    }
}

/// `holdsFieldsInHand`: the checker holds this record's fields (a node
/// literal, an extraction, a write's handle) rather than a system's schema
/// describing them. A declared shape's graph is not told apart from a
/// system's here.
pub fn holds_fields_in_hand(position: &Position) -> bool {
    match position {
        Position::Extract { .. } | Position::Handle(_) | Position::Local(_) => true,
        Position::MaybeEmpty(of) => holds_fields_in_hand(of),
        Position::OneOf(members) => members.iter().all(holds_fields_in_hand),
        Position::Position(_) | Position::Union(_) | Position::Meta { .. } | Position::Closure(_) => false,
    }
}

/// A value with no fields to read: text (an enum's value is text), a number,
/// a true/false value, a date, a date and time, or a file (`FieldlessScalar`).
#[derive(Clone, Copy)]
enum FieldlessScalar {
    Text,
    Number,
    Boolean,
    Date,
    Datetime,
    File,
}

impl FieldlessScalar {
    /// `SCALAR_NOUNS`: what it is, what has no fields, and the bare word.
    fn nouns(self) -> (&'static str, &'static str, &'static str) {
        match self {
            FieldlessScalar::Text => ("text", "a text", "text"),
            FieldlessScalar::Number => ("a number", "a number", "number"),
            FieldlessScalar::Boolean => ("a true/false value", "a true/false value", "value"),
            FieldlessScalar::Date => ("a date", "a date", "date"),
            FieldlessScalar::Datetime => ("a date and time", "a date and time", "date and time"),
            FieldlessScalar::File => ("a file", "a file", "file"),
        }
    }
}

/// The value `ty` describes, when no field can be read off it, and how many
/// lists deep it sits: a list reads a field off each member, so a list has
/// the fields its members have, and none where they have none.
fn fieldless(ty: &Ty) -> Option<(FieldlessScalar, usize)> {
    let scalar = match strip_absent(&unbranded(ty)) {
        Ty::Text | Ty::Owned(_) | Ty::Enum { .. } => FieldlessScalar::Text,
        Ty::Number => FieldlessScalar::Number,
        Ty::Boolean => FieldlessScalar::Boolean,
        Ty::Date => FieldlessScalar::Date,
        Ty::Datetime => FieldlessScalar::Datetime,
        Ty::File => FieldlessScalar::File,
        list @ (Ty::List { .. } | Ty::Tuple { .. }) => {
            let (scalar, lists) = fieldless(&collection_element_of(list)?)?;
            return Some((scalar, lists + 1));
        }
        _ => return None,
    };
    Some((scalar, 0))
}

struct ScalarFieldRead {
    root: String,
    field: String,
    scalar: FieldlessScalar,
    /// How many lists deep the value sits: 0 for one value.
    lists: usize,
    /// The value is one member of a union with records (`{ a: 1 } | 5`).
    member: bool,
}

/// The members of a union a key is read off, by what each answers.
struct RecordsAmong {
    /// The record values alone, absence kept; `None` for a list of them alone.
    records: Option<Ty>,
    /// Each list of record values among the members (`{ a: 1 } | [{ a: 1 }]`).
    lists: Vec<Ty>,
    /// The first member with no fields.
    no_fields: Option<(FieldlessScalar, usize)>,
}

/// A union of record values, lists of record values and values with no
/// fields (`{ a: 1 } | [{ a: 1 }] | 5`), or a list of record values alone.
/// `None` unless every member is one of these and one is a record or a list
/// of them: a member whose type is not known keeps the read untyped.
fn records_among(ty: &Ty) -> Option<RecordsAmong> {
    if dict_members(ty).is_some() {
        return Some(RecordsAmong { records: Some(ty.clone()), lists: Vec::new(), no_fields: None });
    }
    let list_of_records = |member: &Ty| matches!(member, Ty::List { .. } | Ty::Tuple { .. }) && collection_element_of(member).is_some_and(|of| dict_members(&of).is_some());
    let members = match strip_absent(ty) {
        Ty::Union(members) => members.to_vec(),
        list if list_of_records(list) => vec![list.clone()],
        _ => return None,
    };
    let mut records = Vec::new();
    let mut lists = Vec::new();
    let mut no_fields = None;
    for member in &members {
        if matches!(member, Ty::Dict { .. }) {
            records.push(member.clone());
        } else if list_of_records(member) {
            lists.push(member.clone());
        } else {
            let none = fieldless(member)?;
            no_fields.get_or_insert(none);
        }
    }
    let present = match records.len() {
        0 if lists.is_empty() => return None,
        0 => return Some(RecordsAmong { records: None, lists, no_fields }),
        1 => records.pop()?,
        _ => Ty::Union(Rc::new(records)),
    };
    Some(RecordsAmong { records: Some(if is_maybe_absent(Some(ty)) { maybe_absent(present) } else { present }), lists, no_fields })
}

/// What a name holding a held record (`r = c.Previous`) holds once `path`
/// off it is proven present: the record, present, with the path narrowed.
/// `None` when there is nothing to narrow.
pub fn narrow_held(held: &HeldRecord, maybe_absent: bool, path: &[String]) -> Option<Ty> {
    let position = if maybe_absent { Position::MaybeEmpty(Box::new(held.position.clone())) } else { held.position.clone() };
    let narrowed = narrow_present_path(&position, path)?;
    Some(Ty::HeldRecord(Rc::new(HeldRecord { position: narrowed, live_edge: held.live_edge.clone() })))
}

/// `a.b.c`'s names, when the read is dots and nothing else.
fn dot_chain(expr: &Expression) -> Option<Vec<&str>> {
    match expr {
        // In a hop's WHERE the last name of a chain is lowered as the edge's own property.
        Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. } => Some(vec![property_type_id.as_str()]),
        Expression::Traverse { alias_root: Some(head), steps, expression, .. } if steps.is_empty() => {
            let mut chain = vec![head.as_str()];
            chain.extend(dot_chain(expression)?);
            Some(chain)
        }
        _ => None,
    }
}

/// `closedFieldsOf`: every field a hop landing on `position` carries — read
/// or write-only — when its type is known and closed; `None` when a record
/// there may carry fields nothing enumerates (an open, undescribed or pending
/// type, or a type that is not a system's record).
fn closed_fields_of(position: Option<&Position>) -> Option<Vec<String>> {
    fn fields_of(schema: Option<&movement_parser::catalog::types::PositionSchema>) -> Option<Vec<String>> {
        let schema = schema?;
        if schema.open_properties == Some(true) || schema.undescribed == Some(true) || schema.pending == Some(true) {
            return None;
        }
        Some(schema.properties.keys().cloned().chain(schema.write_only_properties.iter().flatten().cloned()).collect())
    }
    match position? {
        p @ Position::Position(_) => fields_of(super::position::position_schema_of_ref(p).as_deref()),
        Position::Union(u) => {
            let mut all: Vec<String> = Vec::new();
            for v in &u.variants {
                for f in fields_of(u.instance.schema.positions.get(v))? {
                    if !all.contains(&f) {
                        all.push(f);
                    }
                }
            }
            Some(all)
        }
        _ => None,
    }
}

/// Why a hop's WHERE lands nowhere: it selects none of the members the host
/// evaluated it over. A literal it pins is offered the nearest member.
fn unselected_message(instance: &str, type_name: &str, members: &[String], edge: &EdgeStep) -> String {
    let at = if instance.is_empty() { String::new() } else { format!("'{instance}' has ") };
    let has = if members.is_empty() { String::new() } else { format!(" — it has: {}", members.iter().map(|m| format!("\"{m}\"")).collect::<Vec<_>>().join(", ")) };
    let candidates: Vec<&str> = members.iter().map(String::as_str).collect();
    let pinned = edge.expression_filter.as_deref().map(super::event_address::conjunct_pins).unwrap_or_default();
    let hint = pinned.iter().map(|(_, literal)| crate::families::walks::did_you_mean(literal, &candidates)).find(|hint| !hint.is_empty()).unwrap_or_default();
    let which = match pinned.as_slice() {
        [] => format!("the WHERE on '-[:{}]->' selects", edge.edge_type_id),
        pins => format!("whose {}", pins.iter().map(|(field, literal)| format!("{field} is \"{literal}\"")).collect::<Vec<_>>().join(" and ")),
    };
    format!("{at}no {type_name} {which}{has}{hint}")
}

/// Whether `record` declares `property` as a field holding a record of a
/// named position.
fn holds_record(record: &Position, property: &str) -> bool {
    use movement_parser::catalog::types::{Composite, FieldType};
    // A landing of a node this run built holds what the type it lands on
    // declares; a node the run builds otherwise (`graph<N> { … }`) holds a
    // record where its field is typed as one, by its declaration's field
    // (`field_in`) or by the record read into it.
    let record = match record {
        Position::MaybeEmpty(of) => of,
        Position::Local(local) => match local.run_built.as_deref() {
            Some(built) => built,
            None => return matches!(local.reads.get(property), Some(Some(ty)) if matches!(strip_absent(ty), Ty::HeldRecord(_))),
        },
        other => other,
    };
    let Some(schema) = super::position::position_schema_of_ref(record) else { return false };
    let held = match schema.properties.get(property) {
        Some(FieldType::Composite(Composite::MaybeAbsent { of })) => &**of,
        Some(declared) => declared,
        None => return false,
    };
    matches!(held, FieldType::Composite(Composite::Record { .. })) && held.is_schema()
}

/// The record position a value holds where it may also hold nothing
/// (`Note | null`, as a union of what its arms may hold, however nested);
/// records of several positions are the one of them it may be
/// (`Position::OneOf`). `None` where it cannot be absent or may hold
/// anything but a record.
pub(crate) fn absent_record_position(held: &Ty) -> Option<Position> {
    fn gather<'t>(ty: &'t Ty, absent: &mut bool, found: &mut Vec<&'t Position>) -> bool {
        match ty {
            Ty::Union(members) => members.iter().all(|member| gather(member, absent, found)),
            one => {
                *absent |= is_maybe_absent(Some(one)) || matches!(one, Ty::Absent);
                match strip_absent(one) {
                    Ty::Absent => true,
                    Ty::Union(_) => gather(strip_absent(one), absent, found),
                    Ty::Record(Some(position)) => {
                        found.push(position);
                        true
                    }
                    _ => false,
                }
            }
        }
    }
    let mut absent = false;
    let mut found = Vec::new();
    if !gather(held, &mut absent, &mut found) || !absent {
        return None;
    }
    let joined = super::unions::join_positions(&found)?.position;
    Some(match joined {
        Position::MaybeEmpty(of) => *of,
        one => one,
    })
}

/// How a read reaches what it reads off: whether that may be absent, and
/// whether it is read with `?.`.
#[derive(Clone, Copy)]
struct Through {
    maybe_absent: bool,
    optional: bool,
}

impl Through {
    /// The one rule for `e?.k` (TypeScript's): the read's type, or absent
    /// whenever `e` may be absent, the whole chain past it short circuiting.
    /// A `.` through a value that may be absent is refused where it is
    /// written, and read on as the value once there: one mistake, one
    /// diagnostic.
    fn short_circuit(self, read: Option<Ty>) -> Option<Ty> {
        if self.maybe_absent && self.optional { maybe_absent_opt(read) } else { read }
    }
}
