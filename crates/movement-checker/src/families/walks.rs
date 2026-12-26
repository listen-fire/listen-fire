//! The walks family: what a walk may step along and read off where it lands
//! (`stepEdge`, `readProperty`, `gateHopCapability`, `checkHopLimitOrder`,
//! `checkMetaKey` in typing.ts; `checkPathHead` in check.ts). The type core
//! decides where a step lands; this module reports why one did not, and what
//! a hop asks of a source that cannot do it.
//!
//! Its codes (PORT.md has where the TypeScript raises each):
//!
//! - MOV_AMBIGUOUS_PROPERTY
//! - MOV_ARTIFICIAL_EDGE_UNKNOWN
//! - MOV_AWAIT_IMPURE_WHERE
//! - MOV_AWAIT_REQUIRED
//! - MOV_COLLECTION_NOT_READABLE
//! - MOV_FILTER_NOT_TAKEN (filter_split's)
//! - MOV_HEAD_NOT_A_POSITION
//! - MOV_HOP_CONFIG_UNREAD
//! - MOV_HOP_FILTER_ENGINE (written from hop_read's record)
//! - MOV_HOP_FILTER_RESIDUAL
//! - MOV_HOP_FILTER_UNSUPPORTED
//! - MOV_HOP_LIMIT_UNSUPPORTED
//! - MOV_HOP_ORDER_ENGINE
//! - MOV_HOP_ORDER_UNSUPPORTED
//! - MOV_HOP_PIN_REQUIRED
//! - MOV_LIMIT_NEEDS_ORDER
//! - MOV_META_HOP_RETIRED
//! - MOV_META_UNKNOWN_KEY
//! - MOV_NARROWING
//! - MOV_OLD_EDGE_NOT_A_WRITE
//! - MOV_PARENT_READ_RETIRED
//! - MOV_READ_THROUGH_FIELD
//! - MOV_SHAPE_HOP_RETIRED
//! - MOV_TRANSFORM_HOP_RETIRED
//! - MOV_TRAVERSE_UNKNOWN_EDGE
//! - MOV_EVENT_UNDESCRIBED
//! - MOV_UNBOUNDED_EDGE (filter_split's)
//! - MOV_TYPE_NAME_AMBIGUOUS
//! - MOV_UNDESCRIBED_POSITION
//! - MOV_UNKNOWN_POSITION
//! - MOV_UNKNOWN_PROPERTY
//! - MOV_UNREACHABLE_BRANCH
//! - MOV_WALK_OFF_HELD_RECORD
//! - MOV_WALK_ROOT_NOT_RECORD
//! - MOV_WALK_ROOTLESS

use indexmap::IndexMap;
use movement_parser::ast::{PathHead, PathRoot};
use movement_parser::catalog::types::{CollectionSchema, EdgeCapability, EdgeSchema, PositionSchema, PushMode};
use movement_parser::lowering::expression::{AggregationFunction, EdgeStep, Expression, FilterOperator, ListElement, LogicalOp, ObjectMember, OrderDirection, StaticValue, TraversalStep};

use movement_parser::surface::phrase::spell_word;

use crate::codes;
use crate::families::values::quote_name;
use crate::diagnostic::{AbsentRead, Diagnostic, Severity};
use crate::scope::{Resolution, ScopeId};
use crate::types::field::{CollectionOrder, HeldRecord, Ty, spell_type, holds_records, record_head_position};
use crate::types::scope_env::SymbolTypes;
use crate::types::event_address::conjuncts;
use crate::types::infer::Typing;
use crate::types::position::{EdgeLanding, Instance, Position, describe_position, display_name_of, is_artificial_edge, position_schema_of_ref, union_reads_nothing};
use crate::types::unions::residual_union;

/// The engine-made edge to the record as it stood before a write.
pub const OLD_EDGE: &str = "@old";

/// `POSITION_SENTINEL`: a read of "the positions themselves".
const POSITION_SENTINEL: &str = "__movement_position__";

/// Called by the type core after each edge step it types (`stepEdge`):
/// `landing` is `None` when the walk had already lost its position.
pub fn observe_step(typing: &mut Typing, from: Option<&Position>, step: &EdgeStep, landing: Option<&EdgeLanding>) {
    if let Some(from) = from {
        report_step(typing, from, &step.edge_type_id, step.expression_filter.as_deref());
    }
    crate::families::writes::report_write_only_edge(typing, from, step, landing);
}

/// `stepEdge`, the reporting half: what the TypeScript says while stepping
/// `edge` off `from`.
fn report_step(typing: &mut Typing, from: &Position, edge: &str, filter: Option<&Expression>) {
    if edge.starts_with('#') {
        return;
    }
    if is_artificial_edge(edge) && !matches!(from, Position::MaybeEmpty(_)) {
        report_artificial_step(typing, from, edge);
        return;
    }
    match from {
        // The typing walks each record it may be (`stepEveryMember`).
        Position::OneOf(_) => {}
        Position::Meta { instance } => match instance.schema.collections.get(edge) {
            None => {
                let available: Vec<&str> = instance.schema.collections.keys().map(String::as_str).collect();
                typing.report(
                    codes::TRAVERSE_UNKNOWN_EDGE,
                    format!("'{}' has no collection '{edge}'{}", instance.name, it_has(&available)),
                );
            }
            Some(collection) if collection_refused(typing, collection) => {
                let module = instance.adapter.as_deref().unwrap_or(&instance.name);
                let message = match (instance.schema.writable_roots.contains_key(&collection.target), collection.listenable == Some(true)) {
                    (true, false) => format!("can be written to but not read: the {module} module lists nothing along it"),
                    (false, true) => format!("can be listened to but not read: the {module} module only announces what arrives on it"),
                    (true, true) => format!("can be written to and listened to but not read: the {module} module lists nothing along it"),
                    (false, false) => format!("can't be read: the {module} module lists nothing along it"),
                };
                typing.report(codes::COLLECTION_NOT_READABLE, format!("'-[:{edge}]->' off {} {message}", instance.name));
            }
            Some(_) => {}
        },
        Position::Position(_) | Position::Handle(_) => {
            let schema = match (position_schema_of_ref(from), from) {
                (Some(schema), _) => schema.into_owned(),
                (None, Position::Handle(h)) if h.edges.is_some() => {
                    let edges = h.edges.clone().unwrap_or_else(|| unreachable!("checked above"));
                    let Ok(mut schema) = serde_json::from_value::<PositionSchema>(serde_json::json!({ "properties": {}, "edges": {} })) else { return };
                    schema.edges = edges;
                    schema
                }
                _ => return,
            };
            let Some(edge_schema) = schema.edges.get(edge) else {
                if report_undescribed(typing, from, &schema, &format!("the edge '{edge}'")) || schema.open_properties == Some(true) {
                    return;
                }
                let available: Vec<&str> = schema.edges.keys().map(String::as_str).collect();
                typing.report(codes::TRAVERSE_UNKNOWN_EDGE, format!("{} has no edge '{edge}'{}", describe_position(from), it_has(&available)));
                return;
            };
            if edge_schema.listenable == Some(true) && !typing.describing {
                report_listenable_step(typing, &describe_edge_owner(from), edge, edge_is_readable(edge_schema), filter);
            }
            // A write-only edge is the writes family's (MOV_WRITE_ONLY_EDGE).
        }
        Position::Union(u) => {
            if u.variants.is_empty() {
                typing.report(
                    codes::UNREACHABLE_BRANCH,
                    format!("the tests above already cover every kind this can be, so nothing reaches here — '{edge}' can't be traversed"),
                );
                return;
            }
            let carrying: Vec<&String> =
                u.variants.iter().filter(|v| u.instance.schema.positions.get(*v).is_some_and(|p| p.edges.contains_key(edge))).collect();
            let carried: Vec<&EdgeSchema> = carrying.iter().map(|v| &u.instance.schema.positions[v.as_str()].edges[edge]).collect();
            if union_reads_nothing(&carried).is_some() {
                return; // MOV_WRITE_ONLY_EDGE: the writes family's.
            }
            if carrying.len() == u.variants.len() {
                // Held to the rule one record type's edge is.
                if carried.iter().all(|e| e.listenable == Some(true)) && !typing.describing {
                    report_listenable_step(typing, &describe_position(from), edge, carried.iter().all(|e| edge_is_readable(e)), filter);
                }
                return;
            }
            if !carrying.is_empty() {
                let shown: Vec<String> = carrying.iter().map(|v| format!("{}'s {}", u.instance.name, display_name_of(&u.instance, v))).collect();
                let example = typing.code(&narrowing_example(u, &carrying));
                typing.report(
                    codes::NARROWING,
                    format!(
                        "'{edge}' is an edge of {} only — narrow with an {} test (e.g. `{example}`) before traversing it",
                        shown.join(" / "),
                        spell_word("IS")
                    ),
                );
                return;
            }
            typing.report(codes::TRAVERSE_UNKNOWN_EDGE, format!("no variant of {} has an edge '{edge}'", describe_position(from)));
        }
        Position::Extract { node, .. } => {
            if !node.declared && !node.children.contains_key(edge) {
                let available: Vec<&str> = node.children.keys().map(String::as_str).collect();
                typing.report(codes::TRAVERSE_UNKNOWN_EDGE, format!("{} has no nested node '{edge}'{}", describe_position(from), it_has(&available)));
            }
        }
        Position::Closure(closure) => {
            typing.report(
                codes::TRAVERSE_UNKNOWN_EDGE,
                format!("{} is a closure — there is nothing to traverse off one. Call it, and traverse what it returns.", closure.label),
            );
        }
        Position::Local(local) => match local.edges.as_ref().and_then(|e| e.get(edge)) {
            None => {
                let available: Vec<&str> = local.edges.iter().flat_map(|e| e.keys()).map(String::as_str).collect();
                let message = if available.is_empty() {
                    let reads: Vec<String> = local.reads.keys().map(|name| format!("'.{name}'")).collect();
                    format!("{} has no edges — read what it carries with a dot: {}", local.label, reads.join(" or "))
                } else {
                    format!("{} has no edge '{edge}' — it has: {}", local.label, available.join(", "))
                };
                typing.report(codes::TRAVERSE_UNKNOWN_EDGE, message);
            }
            Some(local_edge) => {
                if local_edge.schema.listenable == Some(true) && typing.awaited {
                    report_await_unjudgeable(typing, edge, filter);
                }
            }
        },
        Position::MaybeEmpty(of) => report_step(typing, of, edge, filter),
    }
}

/// A hop along an edge its module announces arrivals on, off `owner`: a
/// wait takes one, and any other read lists it, which only a readable edge
/// allows.
fn report_listenable_step(typing: &mut Typing, owner: &str, edge: &str, readable: bool, filter: Option<&Expression>) {
    if typing.awaited {
        report_await_unjudgeable(typing, edge, filter);
        return;
    }
    if !readable {
        let wait = typing.step_root.as_ref().map(|root| format!(" Wait for one: `await {root}-[:{edge}]->`")).unwrap_or_default();
        typing.report(codes::AWAIT_REQUIRED, format!("'-[:{edge}]->' on {owner} can't be listed — its module only announces what arrives on it.{wait}"));
        return;
    }
    typing.watchable_reads.push(edge.to_string());
}

/// MOV_AWAIT_IMPURE_WHERE: a wait's WHERE is judged against each candidate,
/// so it reads only the record and literals, and calls only pure functions.
fn report_await_unjudgeable(typing: &mut Typing, edge: &str, filter: Option<&Expression>) {
    let Some(filter) = filter else { return };
    let env = typing.env;
    let purity = |name: &str| env.plugin(name).map(|spec| spec.pure());
    if is_judgeable_predicate(filter, &purity) {
        return;
    }
    match unjudgeable_call(filter, &purity) {
        Some((name, why)) => typing.report(
            codes::AWAIT_IMPURE_WHERE,
            format!(
                "The WHERE on '-[:{edge}]->' calls '{name}', which {why} — an 'await' judges its condition against each candidate without re-running the movement, so it calls only pure functions: a built-in that reads no clock, model or source, or a plugin that declares itself pure."
            ),
        ),
        None => report_await_impure_where(typing, edge),
    }
}

fn report_await_impure_where(typing: &mut Typing, edge: &str) {
    typing.report(
        codes::AWAIT_IMPURE_WHERE,
        format!(
            "The WHERE on '-[:{edge}]->' has to run in the app (it uses EXISTS or a call), which an 'await' can't do — its condition is evaluated against each candidate without re-running the movement. Narrow it with a pure predicate over the awaited record's own fields."
        ),
    );
}

/// `stepArtificialEdge`, the reporting half.
fn report_artificial_step(typing: &mut Typing, from: &Position, edge: &str) {
    if edge != OLD_EDGE {
        typing.report(
            codes::ARTIFICIAL_EDGE_UNKNOWN,
            format!("'-[:{edge}]->': '@' names an edge the engine makes, not one a system declares — the only one is '{OLD_EDGE}' (the record as it stood before a write)"),
        );
        return;
    }
    if matches!(from, Position::Handle(h) if h.written) {
        return;
    }
    typing.report(
        codes::OLD_EDGE_NOT_A_WRITE,
        format!(
            "only a handle a write returned has an '{OLD_EDGE}' (the record as it stood before that write), and {} is not one — a record a match or a traversal found already is the record as it stands, so read it directly",
            describe_position(from)
        ),
    );
}

/// The record an edge is declared on, as a sentence about that edge names
/// it: `chat's Message`.
pub fn describe_edge_owner(from: &Position) -> String {
    match from {
        Position::Position(p) => format!("{}'s {}", p.instance.name, display_name_of(&p.instance, &p.position)),
        Position::Handle(h) if let Some(position) = &h.position => format!("{}'s {}", h.instance.name, display_name_of(&h.instance, position)),
        Position::MaybeEmpty(of) => describe_edge_owner(of),
        _ => describe_position(from),
    }
}

/// A read along a root collection its module only writes to or announces
/// on: a wait on one it announces on is no read.
fn collection_refused(typing: &Typing, collection: &CollectionSchema) -> bool {
    collection.readable == Some(false) && !typing.address && !(typing.awaited && collection.listenable == Some(true))
}

/// `edgeIsReadable`: an edge reads unless it says it does not.
pub(crate) fn edge_is_readable(edge: &EdgeSchema) -> bool {
    edge.readable != Some(false)
}

/// ` — it has: a, b` when there is anything to list.
fn it_has(available: &[&str]) -> String {
    if available.is_empty() { String::new() } else { format!(" — it has: {}", available.join(", ")) }
}

/// The edges a record of `schema` has, which a walk reaches and a dot read
/// does not.
fn and_edges(schema: &PositionSchema) -> String {
    let edges: Vec<&str> = schema.edges.keys().map(String::as_str).filter(|e| !e.starts_with('#') && !is_artificial_edge(e)).collect();
    if edges.is_empty() { String::new() } else { format!("; and edges, walked (`-[:…]->`) rather than read: {}", edges.join(", ")) }
}

/// A dot read off a record (`n.Repository`, `n.Metadata.crm_id`): the name it
/// is written off when the read starts at one (`n`), the name read, and the
/// names it reads on past that (`crm_id`).
pub struct FieldRead<'a> {
    pub root: Option<&'a str>,
    pub property: &'a str,
    pub rest: &'a [&'a str],
}

impl FieldRead<'_> {
    /// `n.Metadata`, or `'Metadata'` when the read starts at no name.
    pub fn label(&self) -> String {
        match self.root {
            Some(root) => format!("{}.{}", quote_name(root), quote_name(self.property)),
            None => quote_name(self.property),
        }
    }
}

/// A name read as a field off a record that is one of its edges instead,
/// said with the walk that reaches it (`n.Repository` is
/// `n-[:Repository]->`). Off a held record, the walk is the live record's
/// (`c.Current.Role` is `c-[:Record]->-[:Role]->`). True when it fired.
pub fn report_edge_read_as_field(typing: &mut Typing, position: &Position, read: &FieldRead, held: Option<&HeldRead>) -> bool {
    if let Position::MaybeEmpty(of) = position {
        return report_edge_read_as_field(typing, of, read, held);
    }
    let Some(schema) = position_schema_of_ref(position) else { return false };
    if schema.properties.contains_key(read.property) || !schema.edges.contains_key(read.property) {
        return false;
    }
    let after: String = read.rest.iter().map(|name| format!(".{}", quote_name(name))).collect();
    let hop = format!("-[:{}]->{after}", quote_name(read.property));
    let message = match held {
        Some(held) => format!(
            "'{}' is an edge of {}, not a field, and {} holds that record's fields as a value, not the record: {}",
            read.property,
            describe_position(position),
            held.spelled,
            held.live_walk(&hop)
        ),
        None => format!("'{}' is an edge of {}, not a field — walk it: `{}{hop}`", read.property, describe_position(position), read.root.map(quote_name).unwrap_or_default()),
    };
    typing.report(codes::UNKNOWN_PROPERTY, message);
    true
}

/// A read off what a `record` field holds (`c.Current`, or a name bound to
/// it): how it is spelled, and the name holding the field when the read
/// spells it (`c`), so a refusal can spell the walk to the live record.
pub struct HeldRead<'a> {
    pub spelled: String,
    /// The value's code (`c.Previous`, `r`).
    pub subject: String,
    pub holder: Option<&'a str>,
    pub held: &'a HeldRecord,
}

impl HeldRead<'_> {
    /// Where the walk `hop` starts instead: the live record.
    pub(crate) fn live_walk(&self, hop: &str) -> String {
        match (&self.held.live_edge, self.holder) {
            (Some(edge), Some(holder)) => format!("walk it off the live record — `{}-[:{}]->{hop}`", quote_name(holder), quote_name(edge)),
            (Some(edge), None) => format!(
                "walk it off the live record, reached from the record {} was read off along '{edge}' — `…-[:{}]->{hop}`",
                self.spelled,
                quote_name(edge)
            ),
            (None, _) => format!("walk it off the live record, reached from the record {} was read off", self.spelled),
        }
    }
}

/// `MOV_ABSENT_REQUIRED`: a field read through a value that may be absent
/// (`c.Previous.Stage`, where a created row has no previous; `x.Name`, where
/// `x = only(…)` may find nothing), as TypeScript refuses `x.F` where `x` may
/// be undefined. `x?.F` reads it, absent when `x` is; `exists(x)` proves it
/// present in the right side of an AND, `NOT exists(x)` in the right side of
/// an OR, and either in the arm of an `if` it decides. The fix, `?.`, is
/// placed by the slot the read is in (`absent_read_fixes`).
pub fn report_read_through_absent(typing: &mut Typing, subject: &str, field: &str) {
    let read = format!("{subject}.{}", quote_name(field));
    let optional = format!("{subject}?.{}", quote_name(field));
    // A nested call's or an index's staged value (`only(…)`, `r[0]`) has no
    // name to show.
    let staged = subject.is_empty() || subject.chars().any(|c| crate::families::calls::is_nested_call_name(&c.to_string()));
    let and = if typing.hop_where.is_some() { "AND" } else { "&&" };
    // An index read is tested as written (`exists` takes only a name or a
    // field read); a call's result is never narrowed, each call answering anew.
    let entry = typing.env.entry_read_text(subject.trim_matches('`'));
    // A call's answer is named by the function; another value by nothing.
    let answered = typing
        .hoisted
        .get(subject.trim_matches('`'))
        .and_then(|text| crate::families::calls::callee_written(text))
        .map_or_else(|| "this value may be absent".to_string(), |callee| format!("'{callee}' may answer nothing"));
    let message = match (staged, typing.hop_where.is_some()) {
        (true, _) => match entry {
            Some(entry) => {
                let read = format!("{entry}.{}", quote_name(field));
                format!(
                    "'{entry}' may be absent, and '{read}' reads through it. Read it with `{entry}?.{}` (absent when '{entry}' is), or test it first: `{entry} != null {and} {read} …`.",
                    quote_name(field)
                )
            }
            None => format!(
                "{answered}, and '.{}' reads through it. Read it with `?.{}` (absent when the value is), or name the value and test the name first: `x = …`, then `exists(x)`.",
                quote_name(field),
                quote_name(field)
            ),
        },
        (false, true) => format!(
            "'{subject}' may be absent, and '{read}' reads through it. Read it with `{optional}` (absent when '{subject}' is), or test it first: `exists({subject}) AND {read} …`."
        ),
        (false, false) => format!(
            "'{subject}' may be absent, and '{read}' reads through it. Read it with `{optional}` (absent when '{subject}' is), or test it first: `exists({subject}) && {read} …`, or read it inside `if (exists({subject})) {{ … }}`."
        ),
    };
    // Only a named value read outside a WHERE folds with its other reads: the
    // one test that narrows it (`if (x == null) …`) answers them all.
    let binding = (!staged && typing.hop_where.is_none()).then(|| typing.env.binding_of(written_root(subject))).flatten();
    typing.report(codes::ABSENT_REQUIRED, message);
    if let Some(diagnostic) = typing.diagnostics.last_mut() {
        diagnostic.read_through = Some((subject.to_string(), field.to_string()));
        diagnostic.absent_read = binding.map(|binding| AbsentRead { binding, subject: subject.to_string(), field: field.to_string() });
    }
}

/// A field read with `.` off a walk whose edge may hold no record
/// (`m-[:Home]->.Title`): the read off a record that may be absent, said of
/// the walk as written (`walk`, where it can be spelled), with `?.` as its
/// fix. A walk is not narrowed by a test of itself, so the other remedy is
/// to name it.
pub fn report_walk_read_absent(typing: &mut Typing, walk: Option<&str>, field: &str) {
    let quoted = quote_name(field);
    let message = match walk {
        Some(walk) => format!(
            "'{walk}' may hold no record, and '{walk}.{quoted}' reads through it. Read it with `{walk}?.{quoted}` (absent when it holds none), or name the record and test the name first: `x = {walk}`, then `exists(x)`."
        ),
        None => format!(
            "this walk may hold no record, and '.{quoted}' reads through it. Write ?. in place of the . (the read is absent when it holds none), or name the record and test the name first, then read '{quoted}' off the name. (The walk has a WHERE, a LIMIT or a backwards hop, so it cannot be spelled back here.)"
        ),
    };
    typing.report(codes::ABSENT_REQUIRED, message);
    if let (Some(walk), Some(diagnostic)) = (walk, typing.diagnostics.last_mut()) {
        diagnostic.read_through = Some((walk.to_string(), field.to_string()));
    }
}

/// `MOV_ABSENT_REQUIRED` for a read on past a field of the record a walk
/// that may hold none lands on (`m-[:E]->.Held.Field`). `?.` reads one field
/// deep, so the only remedy is to name the record and test the name.
pub fn report_walk_deep_read_absent(typing: &mut Typing, walk: Option<&str>, read: &str) {
    let message = match walk {
        Some(walk) => format!(
            "'{walk}' may hold no record, and '{walk}.{read}' reads through it. Name the record and test the name first: `x = {walk}`, then `exists(x)`, and read `x.{read}` where it holds one."
        ),
        None => format!(
            "this walk may hold no record, and '.{read}' reads through it. Name the record and test the name first, then read .{read} off the name where it holds one. (The walk has a WHERE, a LIMIT or a backwards hop, so it cannot be spelled back here.)"
        ),
    };
    typing.report(codes::ABSENT_REQUIRED, message);
}

/// The name a read as written starts at: `c` in `c.Previous`, `my inv` in
/// `` `my inv`.Stage ``.
fn written_root(subject: &str) -> &str {
    let mut quoted = false;
    let end = subject
        .char_indices()
        .find(|&(_, c)| {
            if c == '`' {
                quoted = !quoted;
            }
            c == '.' && !quoted
        })
        .map_or(subject.len(), |(i, _)| i);
    subject[..end].trim_matches('`')
}

/// `MOV_ABSENT_REQUIRED`, once per value: the reads `report_read_through_absent`
/// refused through one binding and one value become one report at the first,
/// naming each field and line, its fix every read's `?.`. Many reports of one
/// cause bury the others, and the one test that narrows the value answers
/// them all. A value read once keeps its own report.
pub fn fold_absent_reads(diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let key = |d: &Diagnostic| d.absent_read.as_ref().map(|r| (r.binding, r.subject.clone()));
    let mut groups: IndexMap<(crate::scope::SymbolId, String), Vec<usize>> = IndexMap::new();
    for (i, d) in diagnostics.iter().enumerate() {
        if let Some(k) = key(d) {
            groups.entry(k).or_default().push(i);
        }
    }
    let mut folded: std::collections::HashMap<usize, Option<Diagnostic>> = std::collections::HashMap::new();
    for members in groups.values().filter(|m| m.len() > 1) {
        let reads: Vec<&Diagnostic> = members.iter().map(|&i| &diagnostics[i]).collect();
        folded.insert(members[0], Some(folded_report(&reads)));
        for &i in &members[1..] {
            folded.insert(i, None);
        }
    }
    diagnostics
        .into_iter()
        .enumerate()
        .filter_map(|(i, d)| match folded.remove(&i) {
            Some(replacement) => replacement,
            None => Some(d),
        })
        .collect()
}

fn folded_report(reads: &[&Diagnostic]) -> Diagnostic {
    let subject = reads[0].absent_read.as_ref().map(|r| r.subject.clone()).unwrap_or_default();
    let mut fields: Vec<String> = Vec::new();
    let mut lines: Vec<usize> = Vec::new();
    let mut edits: Vec<serde_json::Value> = Vec::new();
    for read in reads {
        if let Some(r) = &read.absent_read {
            let field = quote_name(&r.field);
            if !fields.contains(&field) {
                fields.push(field);
            }
        }
        if !lines.contains(&read.span.start.line) {
            lines.push(read.span.start.line);
        }
        for edit in read.fix.as_ref().and_then(|f| f.get("edits")).and_then(|e| e.as_array()).into_iter().flatten() {
            if !edits.contains(edit) {
                edits.push(edit.clone());
            }
        }
    }
    lines.sort_unstable();
    let lines = in_words(&lines.iter().map(|l| l.to_string()).collect::<Vec<_>>());
    let line_word = if lines.contains(' ') { "lines" } else { "line" };
    // The example read is one that needs no backticks, where there is one.
    let first = fields.iter().find(|f| !f.starts_with('`')).or(fields.first()).cloned().unwrap_or_default();
    let read = match fields.as_slice() {
        [one] => format!("'{subject}.{one}' reads through it ({line_word} {lines})"),
        _ => format!("{} fields are read through it: {} ({line_word} {lines})", fields.len(), in_words(&fields)),
    };
    let message = format!(
        "'{subject}' may be absent, and {read}. Test it once before the first read: `if ({subject} == null) {{ fail(\"…\") }}`, or read each with `?.` (`{subject}?.{first}`, absent when '{subject}' is), or read them inside `if (exists({subject})) {{ … }}`."
    );
    let anchor = reads.iter().map(|d| d.span).min_by_key(|s| (s.start.line, s.start.col)).unwrap_or(reads[0].span);
    Diagnostic {
        fix: (!edits.is_empty()).then(|| serde_json::json!({ "edits": edits, "safe": true })),
        // Past only where every read it folds is.
        past: reads.iter().all(|read| read.past),
        ..Diagnostic::error(codes::ABSENT_REQUIRED, message, anchor)
    }
}

/// `a`, `a and b`, `a, b and c`.
fn in_words(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Places the fix of each read `report_read_through_absent` refused in
/// `slot`: `?.` for its `.`. The two read alike (absent when the value is),
/// so an upgrade applies it unasked. A read refused twice takes the places it
/// is written in order.
pub fn absent_read_fixes(slot: &movement_parser::ast::ExprSlot, diagnostics: &mut [crate::diagnostic::Diagnostic]) {
    placed_absent_read_fixes(slot, diagnostics);
}

/// A read's fix placed in its slot: which diagnostic, and where the read is
/// written (UTF-16 offsets into the slot's text): from its start, its `.`,
/// to its end.
struct PlacedRead {
    diagnostic: usize,
    start: usize,
    dot: usize,
    end: usize,
}

fn placed_absent_read_fixes(slot: &movement_parser::ast::ExprSlot, diagnostics: &mut [crate::diagnostic::Diagnostic]) -> Vec<PlacedRead> {
    let mut placed = Vec::new();
    if !diagnostics.iter().any(|d| d.read_through.is_some()) {
        return placed;
    }
    let Ok(tree) = movement_parser::expr::parse_expression_raw(&slot.raw) else { return placed };
    let units: Vec<u16> = slot.raw.encode_utf16().collect();
    let spelled = |text: &str| text.chars().filter(|c| !c.is_whitespace() && *c != '`').collect::<String>();
    let reads = movement_parser::tree::member_reads(&tree);
    let mut taken = vec![false; reads.len()];
    for (index, diagnostic) in diagnostics.iter_mut().enumerate() {
        let Some((subject, field)) = diagnostic.read_through.take() else { continue };
        let written = spelled(&subject);
        let found = reads.iter().enumerate().position(|(i, (object, name, optional))| {
            let at = object.at();
            !taken[i] && !optional && name.text == field && spelled(&String::from_utf16_lossy(&units[at.start..at.end])) == written
        });
        let Some(i) = found else { continue };
        taken[i] = true;
        let (object, name, _) = reads[i];
        // A read through the record before a write is mended by hand, never
        // by `upgrade` (the 0.17 ruling: the less rewritten unasked, the better).
        if matches!(object, movement_parser::tree::MExpr::Path { hops, .. } if hops.iter().any(|hop| is_artificial_edge(&hop.label.text))) {
            continue;
        }
        let Some(dot) = (object.at().end..name.at.start).rev().find(|&u| units[u] == u16::from(b'.')) else { continue };
        let span = crate::families::calls::span_of_extent(slot, movement_parser::tree::At { start: dot, end: dot });
        diagnostic.fix = Some(serde_json::json!({ "edits": [{ "span": span, "text": "?" }], "safe": true }));
        diagnostic.chained = Some(crate::diagnostic::Chained { subject, field, fixed_absent: false, remedy: None });
        placed.push(PlacedRead { diagnostic: index, start: object.at().start, dot, end: name.at.end });
    }
    placed
}

/// `absent_read_fixes`, each fix then held to where its read stands, as
/// `retype` types a text in the slot's place (its type and what it
/// reports). Every form a message prints, and every fix, checks clean
/// where it is put: `c.Previous?.Score + 1` is refused again (the sum needs
/// a value), so there the fix is withdrawn and the message prints the
/// fallback that does check clean, `(c.Previous?.Score ?? 0) + 1`, or the
/// test where no fallback can be written. Where `?.` is taken (a `??`
/// around it, a field that may be absent) the fix stays. Whether the value
/// the slot makes may be absent is noted for the place it goes to
/// (`refuse_chained_fix_for_required`).
pub fn absent_read_fixes_checked(slot: &movement_parser::ast::ExprSlot, diagnostics: &mut [crate::diagnostic::Diagnostic], retype: &dyn Fn(&str) -> (Option<Ty>, Vec<Diagnostic>)) {
    let placed = placed_absent_read_fixes(slot, diagnostics);
    if placed.is_empty() {
        return;
    }
    let units: Vec<u16> = slot.raw.encode_utf16().collect();
    let text = |range: std::ops::Range<usize>| String::from_utf16_lossy(&units[range]);
    // The slot with each read rewritten by `rewrite`, from the last read back.
    let rewritten = |rewrite: &dyn Fn(&PlacedRead) -> Option<String>| -> Option<String> {
        let mut reads: Vec<&PlacedRead> = placed.iter().collect();
        reads.sort_by_key(|read| std::cmp::Reverse(read.start));
        let mut at = units.len();
        let mut tail = String::new();
        for read in reads {
            if read.end > at {
                return None;
            }
            tail = format!("{}{}{tail}", rewrite(read)?, text(read.end..at));
            at = read.start;
        }
        Some(format!("{}{tail}", text(0..at)))
    };
    let chained = |read: &PlacedRead| format!("{}?{}", text(read.start..read.dot), text(read.dot..read.end));
    let refused = |found: &[Diagnostic]| found.iter().any(|d| d.is_error() && d.code == codes::ABSENT_REQUIRED);
    // Every fix applied, as an upgrade applies them: a `?` before each read's
    // `.`. Reads that overlap (`a.b.c`, `a.b` and `a.b.c` both refused) take
    // one `?` each all the same, where `rewritten` cannot spell them apart.
    let mut fixed = units.clone();
    let mut dots: Vec<usize> = placed.iter().map(|read| read.dot).collect();
    dots.sort_unstable_by_key(|dot| std::cmp::Reverse(*dot));
    for dot in dots {
        fixed.insert(dot, u16::from(b'?'));
    }
    let (fixed_ty, found) = retype(&String::from_utf16_lossy(&fixed));
    let whole = |read: &PlacedRead| text(0..read.start).trim().is_empty() && text(read.end..units.len()).trim().is_empty();
    let remedy = rewritten(&|read| {
        let fallback = retype(&chained(read)).0.as_ref().map(crate::types::field::strip_absent).and_then(crate::families::values::fallback_literal)?;
        let coalesced = format!("{} ?? {fallback}", chained(read));
        Some(if whole(read) { coalesced } else { format!("({coalesced})") })
    })
    .filter(|remedy| {
        let (ty, found) = retype(remedy);
        !refused(&found) && !crate::types::field::is_maybe_absent(ty.as_ref())
    });
    let fixed_absent = crate::types::field::is_maybe_absent(fixed_ty.as_ref());
    let refused_here = refused(&found);
    for read in &placed {
        let diagnostic = &mut diagnostics[read.diagnostic];
        let Some(chained) = diagnostic.chained.as_mut() else { continue };
        chained.fixed_absent = fixed_absent;
        chained.remedy = remedy.clone();
        if refused_here {
            let chained = chained.clone();
            withdraw_chained_fix(diagnostic, &chained, "and a value must be there where it is read", chained.remedy.as_deref().map(|remedy| format!("`{remedy}`")));
        }
    }
}

/// The place a slot's value goes needs a value (a write's field that may
/// not be left absent): a read refused in it whose `?.` would leave the
/// value absent keeps no fix, and its message prints the fallback.
pub fn refuse_chained_fix_for_required(diagnostic: &mut Diagnostic, field: &str) {
    let Some(chained) = diagnostic.chained.clone().filter(|chained| chained.fixed_absent && diagnostic.fix.is_some()) else { return };
    let label = crate::families::names::spell_name(field);
    let needs = format!("and '{label}' needs a value");
    withdraw_chained_fix(diagnostic, &chained, &needs, chained.remedy.as_deref().map(|remedy| format!("'{label}: {remedy}'")));
}

fn withdraw_chained_fix(diagnostic: &mut Diagnostic, chained: &crate::diagnostic::Chained, needs: &str, remedy: Option<String>) {
    let read = format!("{}.{}", chained.subject, quote_name(&chained.field));
    let optional = format!("{}?.{}", chained.subject, quote_name(&chained.field));
    let test = format!("`if (exists({})) {{ … }}`", chained.subject);
    diagnostic.message = match remedy {
        Some(remedy) => format!(
            "'{}' may be absent, and '{read}' reads through it, {needs}: `{optional}` would be absent there too. Write {remedy} to fall back to a value that is always there (the value after `??` is an example: write the one the program means), or read it inside {test}.",
            chained.subject
        ),
        None => format!("'{}' may be absent, and '{read}' reads through it, {needs}: `{optional}` would be absent there too. Read it inside {test}.", chained.subject),
    };
    diagnostic.fix = None;
    diagnostic.absent_read = None;
    diagnostic.chained = None;
}

/// The fixes a slot places (`absent_read_fixes`, `value_itself::place_fixes`)
/// for a head's hops (a listen's WHERE), read as a walk off a stand-in root
/// one column before them.
pub fn head_fixes(head: &PathHead, diagnostics: &mut [crate::diagnostic::Diagnostic]) {
    let at = head.hops_at;
    let Some(col) = at.col.checked_sub(1).filter(|col| *col >= 1) else { return };
    let start = movement_parser::ast::Loc { line: at.line, col };
    let slot = movement_parser::ast::ExprSlot::plain(format!("x{}", head.hops_raw), movement_parser::ast::Span { start, end: head.span.end });
    absent_read_fixes(&slot, diagnostics);
    crate::families::value_itself::place_fixes(&slot, diagnostics);
    crate::families::list_for_one::place_fixes(&slot, diagnostics);
}

/// `MOV_WALK_OFF_HELD_RECORD`: a walk off what a `record` field holds. It
/// holds the record's fields as they were when the value was made, with no
/// identity to fetch an edge by.
pub fn report_walk_off_held(typing: &mut Typing, read: &HeldRead, steps: &[TraversalStep]) {
    let hop: String = steps
        .iter()
        .map(|step| match step {
            TraversalStep::Edge(edge) => format!("-[:{}]->", quote_name(&edge.edge_type_id)),
            _ => "-[…]->".to_string(),
        })
        .collect();
    typing.report(
        codes::WALK_OFF_HELD_RECORD,
        format!(
            "{} is {}, not the record, and a value has no edges to walk: {}",
            read.spelled,
            spell_type(&Ty::HeldRecord(std::rc::Rc::new(read.held.clone()))),
            read.live_walk(&hop)
        ),
    );
}

/// A walk off a value that is not a graph record: `spelled` names the root,
/// `ty` is what it holds. A held record points back to the live record; any
/// other value has no record to point to.
pub fn report_walk_off_value(typing: &mut Typing, spelled: &str, ty: &Ty, steps: &[TraversalStep]) {
    if let Some(held) = crate::types::field::held_record_in(ty) {
        let read = HeldRead { spelled: spelled.to_string(), subject: spelled.trim_matches('\'').to_string(), holder: None, held };
        report_walk_off_held(typing, &read, steps);
        return;
    }
    typing.report(
        codes::WALK_ROOT_NOT_RECORD,
        format!(
            "{spelled} is {}, and a walk starts at a record — a value has no edges to step along. Walk from the record the value was read off, or read the value with the value functions instead.",
            spell_type(ty)
        ),
    );
}

/// A read that goes on past a record's field (`n.Metadata.crm_id`): the
/// engine reads a record's field whole and nothing past it, so the read
/// fails every run that reaches it. Bound to a name first, the field is a
/// value, and a value's own members read. `field` is the field's type when
/// known; `next`, the name read past it when that is a name.
pub fn report_read_through_field(typing: &mut Typing, read: &FieldRead, field: Option<&Ty>, next: Option<&str>) {
    let label = read.label();
    let is = field.map_or("a field".to_string(), |ty| format!("a field of {}", spell_type(ty)));
    let remedy = match (read.root, next) {
        (Some(_), Some(next)) => {
            let bound = bound_name_for(read.property);
            let next = quote_name(next);
            format!(": `{label}.{next}` does not run. Bind the field to a name first — `{bound} = {label}` — then read `{bound}.{next}`")
        }
        _ => ", and nothing past it runs. Bind the field to a name first, then read on from the name".to_string(),
    };
    typing.report(codes::READ_THROUGH_FIELD, format!("'{label}' is {is}, which a record hands over whole{remedy}"));
}

/// A name to bind a field to: its own, lowercased, in the letters a bare name takes.
fn bound_name_for(field: &str) -> String {
    let name: String = field.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    let name = name.trim_matches('_');
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) { "field".to_string() } else { name.to_string() }
}

/// `UndescribedEvent`: the event a movement's parameter is typed against
/// (`<runs-[:Invocation]->>`) when the catalog holds no description of the
/// instance it is on, so the parameter has no position type.
#[derive(Debug, Clone, PartialEq)]
pub struct UndescribedEvent {
    pub instance: String,
    pub event: String,
}

/// MOV_EVENT_UNDESCRIBED for a read or write off `param`, at `span`
/// (`undescribedEventSeverity`, `undescribedEventMessage`): refused.
pub fn undescribed_event_diagnostic(param: &str, event: &UndescribedEvent, span: movement_parser::ast::Span) -> crate::diagnostic::Diagnostic {
    let address = format!("'{}-[:{}]->'", event.instance, event.event);
    let source = format!(
        "The catalog describes it from the system behind '{}': check that its connection resolves and the system answers",
        event.instance
    );
    let message = format!(
        "{address} has no description in the catalog, so a read or write off '{param}' can't be checked — it would be null at run time. {source}, then check again."
    );
    crate::diagnostic::Diagnostic::error(codes::EVENT_UNDESCRIBED, message, span)
}

/// `reportUndescribed`: true when nothing can be checked against `schema`
/// (reported when it is undescribed; silent while it is pending).
fn report_undescribed(typing: &mut Typing, position: &Position, schema: &PositionSchema, what: &str) -> bool {
    if schema.pending == Some(true) {
        return true;
    }
    if schema.undescribed != Some(true) {
        return false;
    }
    let remedy = "Narrow the type that reaches it to a concrete one first.";
    typing.report(
        codes::UNDESCRIBED_POSITION,
        format!("nothing describes {}, so {what} can't be checked here — it would be null at run time. {remedy}", describe_position(position)),
    );
    true
}

/// `reportAmbiguousProperty`.
fn report_ambiguous_property(typing: &mut Typing, position: &Position, schema: &PositionSchema, property: &str) {
    if !schema.ambiguous_properties.as_ref().is_some_and(|names| names.iter().any(|n| n == property)) {
        return;
    }
    typing.report_with(
        codes::AMBIGUOUS_PROPERTY,
        format!(
            "{} has more than one field named '{property}' — this reads the first one. Rename one of them in the connected system to be sure which you get.",
            describe_position(position)
        ),
        Severity::Warning,
    );
}

/// `surfaceNotEnumerated`.
fn surface_not_enumerated(schema: Option<&PositionSchema>) -> bool {
    schema.is_some_and(|s| s.open_properties == Some(true) || s.undescribed == Some(true) || s.pending == Some(true))
}

fn is_write_only(schema: &PositionSchema, property: &str) -> bool {
    schema.write_only_properties.as_ref().is_some_and(|names| names.iter().any(|n| n == property))
}

/// Called by the type core after each dot read off a record (`readProperty`).
pub fn observe_read(typing: &mut Typing, position: Option<&Position>, property: &str, ty: Option<&Ty>) {
    if let Some(position) = position
        && property != POSITION_SENTINEL
    {
        report_read(typing, position, property);
        crate::families::writes::report_write_only_property(typing, Some(position), property, ty);
        report_meaning_changed(typing, position, property);
    }
}

/// MOV_FIELD_MEANING_CHANGED: on a check for an upgrade from before the
/// release its module says changed what the field holds (`changedFields`),
/// a read of it. A warning with nothing to rewrite, which holds the pin until
/// the author has checked the read (`listen-fire upgrade --all`).
pub(crate) fn report_meaning_changed(typing: &mut Typing, position: &Position, property: &str) {
    let Some(pin) = typing.env.upgrading_from().map(str::to_string) else { return };
    let Some(schema) = position_schema_of_ref(position) else { return };
    let Some(changed) = schema.changed_fields.as_ref().and_then(|fields| fields.get(property)) else { return };
    if movement_parser::version::standing(&pin, &changed.release) != movement_parser::version::Standing::OlderKey {
        return;
    }
    // A comparison with values its module says kept their meaning reads the same under both releases.
    if let (Some(compared), Some(unchanged)) = (&typing.compared_with, &changed.unchanged_values)
        && compared.iter().all(|value| unchanged.contains(value))
    {
        return;
    }
    let message = format!("'{property}' changed meaning in {}: {}. Under {pin} it held what it held then: check this read before moving the pin", changed.release, changed.note);
    let mut note = crate::diagnostic::Diagnostic::error(codes::FIELD_MEANING_CHANGED, message, typing.span);
    note.severity = Some(Severity::Warning);
    note.upgrade = Some(true);
    typing.diagnostics.push(note);
}

/// `refuseUnsentFile`: a write handle's file field the write did not send
/// holds the system's description of the file, not the file.
fn refuse_unsent_file(typing: &mut Typing, handle: &crate::types::position::HandlePosition, property: &str, ty: &Ty) {
    if !handle.written || handle.set_fields.as_ref().is_some_and(|set| set.contains(property)) {
        return;
    }
    if !crate::types::field::base_kinds(&crate::types::field::unwrap_list(crate::types::field::strip_absent(ty))).contains(&crate::types::field::BaseKind::File) {
        return;
    }
    typing.report(
        codes::HANDLE_FILE_NOT_SENT,
        format!("'{property}' is a file this write did not send, so the write's handle holds the system's description of it, not the file — read the record back through its edge to get the file, as a walk read does (`h-[:Files]->`), or send the file in this write"),
    );
}

/// `readProperty`, the reporting half. A write-only field is the writes
/// family's (MOV_WRITE_ONLY_PROPERTY), an extracted node's the extraction
/// family's, a retired handle field the records family's.
fn report_read(typing: &mut Typing, position: &Position, property: &str) {
    match position {
        // The typing reads each record it may be (`readEveryMember`).
        Position::OneOf(_) => {}
        Position::Handle(h) => {
            if let Some(declared) = h.result_shape.get(property) {
                refuse_unsent_file(typing, h, property, declared);
                return;
            }
            let schema = position_schema_of_ref(position).map(|s| s.into_owned());
            if let Some(schema) = &schema
                && let Some(from_position) = schema.properties.get(property)
            {
                refuse_unsent_file(typing, h, property, &Ty::from_schema(from_position));
                report_ambiguous_property(typing, position, schema, property);
                return;
            }
            if schema.as_ref().is_some_and(|s| is_write_only(s, property)) {
                return;
            }
            if h.written && crate::families::records::is_retired_handle_field(property) {
                crate::families::records::report_handle_field_retired(typing, property);
                return;
            }
            if let Some(schema) = &schema
                && (report_undescribed(typing, position, schema, &format!("the field '{property}'")) || schema.open_properties == Some(true))
            {
                return;
            }
            if report_edge_read_as_field(typing, position, &FieldRead { root: None, property, rest: &[] }, None) {
                return;
            }
            let mut available: Vec<String> = h.result_shape.keys().cloned().collect();
            for name in schema.iter().flat_map(|s| s.properties.keys()) {
                if !available.contains(name) {
                    available.push(name.clone());
                }
            }
            let available: Vec<&str> = available.iter().map(String::as_str).collect();
            typing.report(
                codes::UNKNOWN_PROPERTY,
                format!(
                    "{} has no field '{property}'{}{}",
                    describe_position(position),
                    if available.is_empty() { String::new() } else { format!(" — it carries: {}", available.join(", ")) },
                    did_you_mean(property, &available)
                ),
            );
        }
        Position::Position(p) => {
            let Some(schema) = position_schema_of_ref(position) else { return };
            let schema = &*schema;
            if schema.properties.contains_key(property) {
                report_ambiguous_property(typing, position, schema, property);
                return;
            }
            let write_typed = crate::types::position::write_typed_names(position);
            if write_typed.iter().any(|name| name == property) {
                return;
            }
            if is_write_only(schema, property) || report_undescribed(typing, position, schema, &format!("the field '{property}'")) {
                return;
            }
            if schema.open_properties == Some(true) || report_edge_read_as_field(typing, position, &FieldRead { root: None, property, rest: &[] }, None) {
                return;
            }
            if crate::families::claims::report_actor_retired(typing, position, schema, property) {
                return;
            }
            let mut available: Vec<&str> = schema.properties.keys().map(String::as_str).collect();
            available.extend(write_typed.iter().map(String::as_str).filter(|name| !schema.properties.contains_key(*name)));
            let hint = match p.instance.schema.narrow_by.as_ref().and_then(|n| n.get(&p.position)).map(Vec::as_slice) {
                Some([first, rest @ ..]) => {
                    let others = if rest.is_empty() {
                        String::new()
                    } else {
                        format!(" (or {})", rest.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", "))
                    };
                    format!(
                        ". If it is a field of one {} only, narrow the hop that lands here to it: test `{first}` == \"…\"{others} in its WHERE",
                        display_name_of(&p.instance, &p.position)
                    )
                }
                _ => String::new(),
            };
            typing.report(
                codes::UNKNOWN_PROPERTY,
                format!(
                    "{} has no field '{property}'{}{}{}{hint}",
                    describe_position(position),
                    it_has(&available),
                    and_edges(schema),
                    did_you_mean(property, &available)
                ),
            );
        }
        Position::Union(u) => {
            if u.variants.is_empty() {
                typing.report(
                    codes::UNREACHABLE_BRANCH,
                    format!("the tests above already cover every kind this can be, so nothing reaches here — '{property}' can't be read"),
                );
                return;
            }
            let schemas: Vec<Option<&PositionSchema>> = u.variants.iter().map(|v| u.instance.schema.positions.get(v)).collect();
            let carrying: Vec<&String> =
                u.variants.iter().zip(&schemas).filter(|(_, s)| s.is_some_and(|s| s.properties.contains_key(property))).map(|(v, _)| v).collect();
            if carrying.is_empty() {
                if schemas.iter().any(|s| s.is_some_and(|s| is_write_only(s, property))) {
                    return;
                }
                if schemas.iter().any(|s| s.is_none() || surface_not_enumerated(*s)) {
                    return;
                }
                let mut available: Vec<&str> = Vec::new();
                for name in schemas.iter().flatten().flat_map(|s| s.properties.keys()) {
                    if !available.contains(&name.as_str()) {
                        available.push(name);
                    }
                }
                typing.report(
                    codes::UNKNOWN_PROPERTY,
                    format!(
                        "no variant of {} has a field '{property}'{}",
                        describe_position(position),
                        if available.is_empty() { String::new() } else { format!(" — its variants have: {}", available.join(", ")) }
                    ),
                );
                return;
            }
            if carrying.len() < u.variants.len() {
                let shown: Vec<String> = carrying.iter().map(|v| format!("{}'s {}", u.instance.name, display_name_of(&u.instance, v))).collect();
                // A test is offered only by a name that stands for the one type.
                let example = match crate::types::position::name_written_for(&u.instance.schema, carrying[0]) {
                    Some(name) => format!("e.g. `{}`", typing.code(&format!("x IS <{}-[:`{name}`]->>", u.instance.name))),
                    None => format!("no test names it: more than one type of '{}' shows '{}'", u.instance.name, display_name_of(&u.instance, carrying[0])),
                };
                typing.report(
                    codes::NARROWING,
                    format!("'{property}' is a field of {} only — narrow with an {} test ({example}) before reading it", shown.join(" / "), spell_word("IS")),
                );
            }
        }
        Position::MaybeEmpty(of) => report_read(typing, of, property),
        Position::Local(local) => {
            if local.reads.contains_key(property) {
                return;
            }
            if local.edges.as_ref().is_some_and(|e| e.contains_key(property)) {
                typing.report(
                    codes::UNKNOWN_PROPERTY,
                    format!("'{property}' is an edge of {} — traverse it ('-[x:{property}]->'), don't read it as a value", local.label),
                );
                return;
            }
            let available: Vec<&str> = local.reads.keys().map(String::as_str).collect();
            typing.report(
                codes::UNKNOWN_PROPERTY,
                format!(
                    "{} has no '{property}'{}",
                    local.label,
                    if available.is_empty() { String::new() } else { format!(" — it carries: {}", available.join(", ")) }
                ),
            );
        }
        Position::Closure(closure) => {
            typing.report(
                codes::UNKNOWN_PROPERTY,
                format!("{} is a closure — there is nothing to read off one. Call it, and read what it returns.", closure.label),
            );
        }
        Position::Extract { .. } | Position::Meta { .. } => {}
    }
}

/// Called by the type core once a hop's ordering is known, before its WHERE
/// is typed (`checkHopLimitOrder`).
pub fn observe_hop_order(typing: &mut Typing, step: &EdgeStep, ordering: CollectionOrder) {
    if typing.describing {
        return;
    }
    let Some(cardinality) = &step.cardinality else { return };
    let Some(limit) = &cardinality.limit else { return };
    if cardinality.order_by.is_some() || ordering != CollectionOrder::Unordered {
        return;
    }
    let n = movement_parser::util::js::number_to_string(limit.0);
    let edge = &step.edge_type_id;
    typing.report(
        codes::LIMIT_NEEDS_ORDER,
        format!(
            "'{edge}' comes back in no particular order, so 'LIMIT {n}' takes some {n} of them — a different {n} each run. Say which ones you mean with an ORDER BY (`-[:{edge} ORDER BY `…` DESC LIMIT {n}]->`)."
        ),
    );
}


/// Called by the type core once a hop's WHERE and ORDER BY are typed
/// (`gateHopCapability`): `from` is where the hop left, `target` where it
/// landed. A hop nothing `fetched` (a listen's hop judged on each arrival)
/// costs no fetch, so what its source can filter is not said of it.
pub fn observe_hop(typing: &mut Typing, from: Option<&Position>, step: &EdgeStep, target: Option<&Position>, fetched: bool) {
    if typing.describing {
        return;
    }
    let Some(from) = from else { return };
    check_pins(typing, step, target);
    let edge = step.edge_type_id.as_str();
    let target_schema = target.and_then(position_schema_of_ref).map(|s| s.into_owned());
    if !split_hop_where(typing, from, step, target_schema.as_ref()) {
        return;
    }
    // A wait reads nothing of a system's root: the engine waits off a record.
    if fetched && !typing.address && !typing.awaited {
        report_filter_here(typing, from, step, target_schema.as_ref());
        report_walk_ceiling(typing, from, step, target_schema.as_ref());
    }
    let Some(capability) = edge_capability_for(from, edge) else { return };
    let root = matches!(from, Position::Meta { .. });
    if let Some(filter) = step.expression_filter.as_deref().filter(|_| fetched) {
        gate_filter(typing, &capability, filter, step, target_schema.as_ref());
    }
    if let Some(order_by) = step.cardinality.as_ref().and_then(|c| c.order_by.as_deref()) {
        let direction = step.cardinality.as_ref().and_then(|c| c.order_direction).unwrap_or(OrderDirection::Asc);
        gate_order(typing, &capability, order_by, direction, edge, target_schema.as_ref(), root);
    }
    if step.cardinality.as_ref().is_some_and(|c| c.limit.is_some()) && !capability.supports_limit {
        typing.report(codes::HOP_LIMIT_UNSUPPORTED, format!("'{edge}' can't be limited here — this source doesn't support LIMIT across that relationship."));
    }
}

/// A hop landing on a type whose fields a read must pin (`pinnedProperties`:
/// the source takes them as the read's arguments, as an MCP tool takes its
/// inputs). Each must be stated `field == value` among the WHERE's top-level
/// conjuncts, the value a literal or a name in scope, and the WHERE must be
/// one the engine sends to the source (a pure one; order_limit.rs
/// `hop_pushdown`): the source reads its arguments out of what it is sent.
fn check_pins(typing: &mut Typing, step: &EdgeStep, target: Option<&Position>) {
    let Some(schema) = target.and_then(position_schema_of_ref) else { return };
    let Some(pinned) = schema.pinned_properties.as_ref().filter(|p| !p.is_empty()) else { return };
    let filter = step.expression_filter.as_deref();
    let pure = filter.is_none_or(is_pure_predicate);
    let sent = pure && filter.is_none_or(|f| membership_on_fields(typing, f));
    let stated: Vec<String> = match filter {
        Some(filter) if sent => conjuncts(filter).into_iter().filter_map(|c| pin_stated(typing, step, c)).collect(),
        _ => Vec::new(),
    };
    let missing: Vec<&str> = pinned.iter().map(String::as_str).filter(|f| !stated.iter().any(|s| s == f)).collect();
    if missing.is_empty() {
        return;
    }
    let edge = &step.edge_type_id;
    let named = and_list(&missing.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>());
    let reads = |field: &str| step.alias.as_ref().map_or_else(|| field.to_string(), |alias| format!("{alias}.{field}"));
    let pins: Vec<String> = pinned.iter().map(|f| format!("{} == …", reads(f))).collect();
    let form = typing.code(&format!("-[{}:{edge} WHERE {}]->", step.alias.as_deref().unwrap_or(""), pins.join(" AND ")));
    let (arguments, each) = if missing.len() == 1 { ("an argument", "it") } else { ("arguments", "each") };
    let why = if !sent && pure {
        format!(
            "the WHERE on '{edge}' tests whether a list that is not a field of the record holds a value, so it runs in the app and is not sent to the source, which takes {named} from it as {arguments} of the read"
        )
    } else if sent {
        format!(
            "'{edge}' takes {named} as {arguments} of the read, so its WHERE must pin {each} with == (to a literal or a name in scope, joined to the rest by AND; an OR, a NOT or another comparison pins nothing)"
        )
    } else {
        format!(
            "the WHERE on '{edge}' calls a function or tests EXISTS, so it runs in the app and is not sent to the source, which takes {named} from it as {arguments} of the read"
        )
    };
    typing.report(codes::HOP_PIN_REQUIRED, format!("{why}. Write `{form}`."));
}

/// The field a conjunct pins: `field == value` either way round, the field
/// read off the record the hop lands on and the value one the engine writes
/// into what it sends (a literal, or a name in scope; traverse.rs
/// `closed_over`).
fn pin_stated(typing: &Typing, step: &EdgeStep, conjunct: &Expression) -> Option<String> {
    let Expression::Compare { op: FilterOperator::Eq, left, right } = conjunct else { return None };
    let in_scope = |name: &str| step.alias.as_deref() != Some(name) && (typing.scalar_type(name).is_some() || typing.env.name_in_scope(name));
    let field = |e: &Expression| match e {
        Expression::Property { property_type_id, field_only } | Expression::EdgeProperty { property_type_id, field_only }
            if *field_only || !in_scope(property_type_id) =>
        {
            Some(property_type_id.clone())
        }
        _ => None,
    };
    let value = |e: &Expression| match e {
        Expression::Static { value } => !matches!(value, StaticValue::Null),
        Expression::Property { property_type_id: name, field_only: false } | Expression::EdgeProperty { property_type_id: name, field_only: false } => {
            in_scope(name)
        }
        Expression::AliasRef { name } => in_scope(name),
        Expression::Traverse { alias_root: Some(root), steps, .. } => steps.is_empty() && step.alias.as_deref() != Some(root.as_str()),
        _ => false,
    };
    match (field(left), field(right)) {
        (Some(name), _) if value(right) => Some(name),
        (_, Some(name)) if value(left) => Some(name),
        _ => None,
    }
}

/// `a`, `a and b`, `a, b and c`.
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// Splits the hop's WHERE into what the edge's module takes and what is
/// checked here (filter_split), and reports a WHERE that cannot be split:
/// no traversal, a read or a wait, ranges over an unbounded edge. False
/// when the hop is refused, here or as it was stepped.
fn split_hop_where(typing: &mut Typing, from: &Position, step: &EdgeStep, target: Option<&PositionSchema>) -> bool {
    if typing.address {
        return true;
    }
    let mut refusals = Vec::new();
    let split = hop_splits(typing, from, step, target, &mut refusals);
    for (code, message) in refusals {
        typing.report(code, message);
    }
    split
}

/// `split_hop_where` off `from`, its refusals pushed to `refusals` once
/// each. A record that may be absent is the record it may be; one of
/// several records is each of them, every member's edge split on its own
/// and landing where that edge lands. `target` is the hop's landing, when
/// known; otherwise the edge's declared one.
fn hop_splits(typing: &Typing, from: &Position, step: &EdgeStep, target: Option<&PositionSchema>, refusals: &mut Vec<(&'static str, String)>) -> bool {
    use crate::families::filter_split::{EdgeView, split_hop};
    static NO_LANDING: std::sync::LazyLock<PositionSchema> = std::sync::LazyLock::new(crate::types::position::empty_position_schema);
    let edge = step.edge_type_id.as_str();
    let (declared, instance, landing): (Declared, &Instance, &str) = match from {
        Position::MaybeEmpty(of) => return hop_splits(typing, of, step, target, refusals),
        Position::OneOf(members) => return members.iter().fold(true, |split, member| hop_splits(typing, member, step, None, refusals) && split),
        Position::Meta { instance } => match instance.schema.collections.get(edge) {
            Some(collection) if collection_refused(typing, collection) => return false,
            Some(collection) => (Declared::Collection(collection), instance.as_ref(), &collection.target),
            None => return true,
        },
        Position::Position(p) => match p.instance.schema.positions.get(&p.position).and_then(|s| s.edges.get(edge)) {
            Some(schema) => (Declared::Edge(schema), p.instance.as_ref(), &schema.target),
            None => return true,
        },
        Position::Handle(h) => match h.position.as_ref().and_then(|name| h.instance.schema.positions.get(name)).and_then(|s| s.edges.get(edge)) {
            Some(schema) => (Declared::Edge(schema), h.instance.as_ref(), &schema.target),
            None => return true,
        },
        _ => return true,
    };
    let module = instance.adapter.as_deref().unwrap_or(&instance.name);
    let view = match declared {
        Declared::Collection(schema) => EdgeView::of_collection(edge, module, schema),
        Declared::Edge(schema) => EdgeView::of_edge(edge, module, schema),
    };
    let target = target.or_else(|| instance.schema.positions.get(landing)).unwrap_or(&NO_LANDING);
    match split_hop(step.expression_filter.as_deref(), step.alias.as_deref(), &view, target) {
        Ok(_) => true,
        Err(untaken) => {
            let refusal = (untaken.code(), untaken.message(&view, step.alias.as_deref()));
            if !refusals.contains(&refusal) {
                refusals.push(refusal);
            }
            false
        }
    }
}

/// The schema a hop's edge is declared by: a system's root collection, or
/// a record's edge.
enum Declared<'a> {
    Collection(&'a CollectionSchema),
    Edge(&'a EdgeSchema),
}

/// `edgeCapabilityFor`.
pub(crate) fn edge_capability_for(from: &Position, edge: &str) -> Option<EdgeCapability> {
    match from {
        Position::Meta { instance } => instance.schema.collections.get(edge)?.capability.clone(),
        Position::Position(_) | Position::Handle(_) => position_schema_of_ref(from)?.edges.get(edge)?.capability.clone(),
        _ => None,
    }
}

/// A fetched hop from a system's root whose WHERE the edge leaves to
/// listen-fire, by declaring it `bounded` or by declaring nothing: every
/// run reads the whole collection and tests every record itself, so the
/// warning says what is read, unless the module states the collection is
/// small. A `native` edge keeps its own
/// refusals and `MOV_HOP_FILTER_RESIDUAL` (`gate_filter`); an edge off a
/// record reads one record's worth and stays silent.
fn report_filter_here(typing: &mut Typing, from: &Position, step: &EdgeStep, target: Option<&PositionSchema>) {
    use crate::families::hop_read::{FilteredBy, filter_here_message, hop_read};
    if !matches!(from, Position::Meta { .. }) || step.expression_filter.is_none() {
        return;
    }
    let leaves_it_here = edge_capability_for(from, &step.edge_type_id).is_none_or(|c| c.filter == Some(PushMode::Bounded));
    if !leaves_it_here {
        return;
    }
    let read = hop_read(typing, from, step, target);
    if read.filtered_by != FilteredBy::Here {
        return;
    }
    let limit = step.cardinality.as_ref().and_then(|c| c.limit).map(|n| n.0);
    if let Some(message) = filter_here_message(&step.edge_type_id, &read, limit) {
        typing.report_with(codes::HOP_FILTER_ENGINE, message, Severity::Warning);
    }
}

/// A fetched hop over an edge whose module cuts a walk at its own ceiling:
/// from 0.18 the run fails when the module says there were more and the
/// hop's LIMIT was not reached, so a hop with no LIMIT within the ceiling is
/// warned before the run.
fn report_walk_ceiling(typing: &mut Typing, from: &Position, step: &EdgeStep, target: Option<&PositionSchema>) {
    use crate::families::hop_read::{hop_read, walk_ceiling_message};
    let read = hop_read(typing, from, step, target);
    let limit = step.cardinality.as_ref().and_then(|c| c.limit).map(|n| n.0);
    if let Some(message) = walk_ceiling_message(&step.edge_type_id, &read, limit) {
        typing.report_with(codes::WALK_CEILING, message, Severity::Warning);
    }
}

fn gate_filter(typing: &mut Typing, cap: &EdgeCapability, filter: &Expression, step: &EdgeStep, target: Option<&PositionSchema>) {
    let edge = step.edge_type_id.as_str();
    match cap.filter {
        None => typing.report(
            codes::HOP_FILTER_UNSUPPORTED,
            format!("'{edge}' can't be filtered here — this source doesn't support a WHERE across that relationship."),
        ),
        Some(PushMode::Native) if !is_pure_predicate(filter) => typing.report(
            codes::HOP_FILTER_UNSUPPORTED,
            format!(
                "This filter has to run in the app (it uses EXISTS or a call), which isn't possible over '{edge}' — an unbounded source. Narrow to a bounded relationship first, then filter."
            ),
        ),
        Some(PushMode::Native) if !membership_on_fields(typing, filter) => typing.report(
            codes::HOP_FILTER_UNSUPPORTED,
            format!(
                "This filter tests whether a list holds a value where the list is not a field of the record (a read on through a field, another hop's record, or a list the movement holds), so it has to run in the app, which isn't possible over '{edge}' — an unbounded source. Narrow to a bounded relationship first, then filter."
            ),
        ),
        Some(PushMode::Native) => {
            let Some(target) = target else { return };
            let Some(tests) = field_tests(filter, target) else { return };
            let mut pushed: Vec<String> = Vec::new();
            let mut residual: Vec<String> = Vec::new();
            for test in tests {
                let described = format!("`{}` ({})", test.field, test.op.1);
                if test.applied { pushed.push(described) } else { residual.push(described) }
            }
            if !residual.is_empty() && pushed.is_empty() {
                let remedies = held_membership(filter, target).map(|test| membership_remedies(test, step, target)).unwrap_or_default();
                typing.report(
                    codes::HOP_FILTER_UNSUPPORTED,
                    format!(
                        "This source can't filter '{edge}' by {} — reading it would mean fetching every record and filtering here. Narrow it by something the source can filter first.{remedies}",
                        residual.join(" or ")
                    ),
                );
            } else if !residual.is_empty() {
                typing.report_with(
                    codes::HOP_FILTER_RESIDUAL,
                    format!(
                        "{} on '{edge}' can't be filtered by the source, so those run here on what comes back — the rest of the WHERE narrows it first. The records you get are the same either way; the fetch is bigger.",
                        residual.join(" and ")
                    ),
                    Severity::Warning,
                );
            }
        }
        // Off a system's root it is warned with what it reads
        // (`report_filter_here`); off a record it reads one record's worth.
        Some(PushMode::Bounded) => {}
    }
}

/// A test in a hop's WHERE of one field of the landing, and whether the
/// source applies it itself: the field's `filterOperators` hold the test's
/// operator.
pub struct FieldTest {
    pub field: String,
    /// The operator's wire name and how a diagnostic says it.
    pub op: (&'static str, &'static str),
    pub applied: bool,
}

/// The tests `filter` makes of the landing's fields, through its boolean
/// structure (`collect_filter_predicates`); a name the landing does not
/// declare is no field of it and is not listed. `None` when the landing
/// declares no capabilities at all: nothing is said of what its source
/// applies, so nothing is refused, and the engine applies the WHERE and the
/// LIMIT after it (`source_applies_where`).
pub fn field_tests(filter: &Expression, target: &PositionSchema) -> Option<Vec<FieldTest>> {
    let caps = target.property_capabilities.as_ref()?;
    Some(
        collect_filter_predicates(filter)
            .into_iter()
            .filter(|(field, _)| target.properties.contains_key(field))
            .map(|(field, op)| {
                let applied = caps.get(&field).and_then(|c| c.filter_operators.as_ref()).is_some_and(|ops| ops.iter().any(|o| filter_op_name(o) == op.0));
                FieldTest { field, op, applied }
            })
            .collect(),
    )
}

/// Whether the source applies the whole of a hop's WHERE itself, so that
/// what it answers is exactly what the WHERE lets through: what the engine
/// sends a hop's LIMIT by (movement-engine traverse.rs `pushdown_args`). A
/// module that applies only part of a WHERE and honours a LIMIT answers its
/// first N by that part, and the WHERE applied after to those N misses every
/// match past them.
///
/// This is stricter than the gate (`gate_filter`, by `field_tests`): the gate
/// asks "is there anything the source can narrow by", this asks "does the
/// source apply all of it", so a WHERE the gate lets pass quietly may still
/// be one the source applies only part of.
///
/// - An edge that declares no capability: no. Nothing is said of what it
///   filters by, so the engine filters, and limits (warned off a system's
///   root as `MOV_HOP_FILTER_ENGINE`, `report_filter_here`).
/// - A source that runs the WHERE in the app (`bounded`, warned off a
///   system's root the same way), or takes no WHERE: no.
/// - A source that filters (`native`) over a landing that declares no
///   capabilities, or is unknown: no, for the same reason.
/// - Otherwise only a top level conjunction (one test, or tests joined by
///   `AND`) each of whose conjuncts is a comparison of a field of the record
///   with a written value, the operator one the field declares in
///   `filterOperators`. A written value is what reaches the module as
///   values once the engine has put in what the hop's scope holds (`held`):
///   a text, number, boolean or date written in the program or held by a
///   name, or a list of them; never null. A template, a `?:`, arithmetic, a
///   read off the record and an ambient reach it as expressions, which a
///   module that applies only the tests it can read ignores. Any `OR` (one
///   of several values is `IN`, sent as one `in`), a `NOT`, and a conjunct
///   of any other shape are the engine's to apply, as modules ignore them.
pub fn source_applies_where(capability: Option<&EdgeCapability>, filter: &Expression, target: Option<&PositionSchema>, held: &dyn Fn(&Expression) -> Option<Sent>) -> bool {
    let Some(capability) = capability else { return false };
    match capability.filter {
        None | Some(PushMode::Bounded) => false,
        Some(PushMode::Native) => match target {
            Some(target) if target.property_capabilities.is_some() => applies_conjuncts(filter, target, held),
            _ => false,
        },
    }
}

/// What the engine sends in place of a leaf of a hop's WHERE that names a
/// value the hop's scope holds (movement-engine traverse.rs `closed_over`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sent {
    /// A text, number or boolean.
    Value,
    /// A list of them.
    List,
}

fn applies_conjuncts(filter: &Expression, target: &PositionSchema, held: &dyn Fn(&Expression) -> Option<Sent>) -> bool {
    match filter {
        Expression::Logical { op: LogicalOp::And, operands } => operands.iter().all(|o| applies_conjuncts(o, target, held)),
        other => declared_comparison(other, target, held),
    }
}

/// `field <op> value`: the landing's field with an operator it declares, and
/// a written value.
fn declared_comparison(expr: &Expression, target: &PositionSchema, held: &dyn Fn(&Expression) -> Option<Sent>) -> bool {
    let Expression::Compare { op, left, right } = expr else { return false };
    let (Expression::Property { property_type_id: field, .. } | Expression::EdgeProperty { property_type_id: field, .. }) = &**left else { return false };
    let declared = target.properties.contains_key(field)
        && target
            .property_capabilities
            .as_ref()
            .and_then(|caps| caps.get(field))
            .and_then(|c| c.filter_operators.as_ref())
            .is_some_and(|ops| ops.iter().any(|o| filter_op_name(o) == filter_op(*op).0));
    declared && held(left).is_none() && written(right, held, true)
}

/// Whether `value` reaches the module as a written value (`declared_comparison`),
/// or, `listed`, as a list of them.
fn written(value: &Expression, held: &dyn Fn(&Expression) -> Option<Sent>, listed: bool) -> bool {
    match (held(value), value) {
        (Some(Sent::Value), _) => true,
        (Some(Sent::List), _) => listed,
        (None, Expression::Static { value }) => !matches!(value, movement_parser::lowering::expression::StaticValue::Null),
        (None, Expression::List { elements }) if listed => {
            elements.iter().all(|e| matches!(e, movement_parser::lowering::expression::ListElement::Expression(e) if written(e, held, false)))
        }
        (None, _) => false,
    }
}

/// Whether a walk's ORDER BY is the edge's declared natural order, its
/// field and its direction (no direction is ascending): the module pages
/// the records in that order, so it applied the walk's order itself.
/// Compared, never parsed, whatever the field's type. The engine's test of
/// a walk its module cut (`cut_answers`, traverse.rs), its early stop, and
/// the checker's ORDER BY gate and ceiling warning all ask this one question.
pub fn module_applies_order(capability: Option<&EdgeCapability>, order_by: &Expression, direction: Option<OrderDirection>) -> bool {
    use movement_parser::catalog::types::Direction;
    let Expression::Property { property_type_id: field, .. } = order_by else { return false };
    let Some(natural) = capability.and_then(|c| c.natural_order.as_ref()) else { return false };
    let direction = match direction {
        Some(OrderDirection::Desc) => Direction::Desc,
        Some(OrderDirection::Asc) | None => Direction::Asc,
    };
    natural.field == *field && natural.direction == direction
}

fn gate_order(
    typing: &mut Typing,
    cap: &EdgeCapability,
    order_by: &Expression,
    direction: OrderDirection,
    edge: &str,
    target: Option<&PositionSchema>,
    root: bool,
) {
    let Expression::Property { property_type_id: field, .. } = order_by else {
        if cap.order.is_some() {
            typing.report_with(
                codes::HOP_ORDER_ENGINE,
                format!(
                    "ORDER BY on '{edge}' runs here, not at the source — this key is read off each record in turn, so the sort happens after the fetch. The order you get is the one you asked for."
                ),
                Severity::Warning,
            );
        }
        return;
    };
    if module_applies_order(Some(cap), order_by, Some(direction)) {
        return;
    }
    match cap.order {
        None => typing.report(
            codes::HOP_ORDER_UNSUPPORTED,
            format!("'{edge}' can't be ordered here — this source doesn't support ORDER BY across that relationship."),
        ),
        Some(PushMode::Native) => {
            let Some(target) = target else { return };
            let Some(caps) = &target.property_capabilities else { return };
            if target.properties.contains_key(field) && caps.get(field).and_then(|c| c.orderable) != Some(true) {
                typing.report(
                    codes::HOP_ORDER_UNSUPPORTED,
                    format!("This source can't order '{edge}' by `{field}` — that field isn't orderable server-side."),
                );
            }
        }
        Some(PushMode::Bounded) if root => typing.report_with(
            codes::HOP_ORDER_ENGINE,
            format!(
                "ORDER BY on '{edge}' runs here, not at the source — everything the WHERE lets through is fetched first and sorted afterwards. The order you get is the one you asked for; the fetch is bigger."
            ),
            Severity::Warning,
        ),
        Some(PushMode::Bounded) => {}
    }
}

/// An operator's wire name and how a diagnostic says it (`FILTER_OP_LABELS`).
fn filter_op(op: FilterOperator) -> (&'static str, &'static str) {
    match op {
        FilterOperator::Eq => ("eq", "equals"),
        FilterOperator::Neq => ("neq", "not equals"),
        FilterOperator::Contains => ("contains", "contains"),
        FilterOperator::Gt => ("gt", ">"),
        FilterOperator::Gte => ("gte", ">="),
        FilterOperator::Lt => ("lt", "<"),
        FilterOperator::Lte => ("lte", "<="),
        FilterOperator::Exists => ("exists", "exists"),
        FilterOperator::In => ("in", "in"),
        FilterOperator::Within => ("within", "within"),
    }
}

fn filter_op_name(op: &movement_parser::catalog::types::FilterOperator) -> &'static str {
    use movement_parser::catalog::types::FilterOperator as Op;
    match op {
        Op::Eq => "eq",
        Op::Neq => "neq",
        Op::Contains => "contains",
        Op::Gt => "gt",
        Op::Gte => "gte",
        Op::Lt => "lt",
        Op::Lte => "lte",
        Op::Exists => "exists",
        Op::In => "in",
        Op::Within => "within",
        Op::ContainsAny => "containsAny",
    }
}

/// The first test in `filter` of whether a list field of the landing holds
/// a value, where the landing does not declare `contains` for that field.
fn held_membership<'e>(filter: &'e Expression, target: &PositionSchema) -> Option<&'e Expression> {
    match filter {
        Expression::Compare { op: FilterOperator::Contains, left, .. } => {
            let (Expression::Property { property_type_id: field, .. } | Expression::EdgeProperty { property_type_id: field, .. }) = left.as_ref() else { return None };
            let declared = target
                .property_capabilities
                .as_ref()
                .and_then(|caps| caps.get(field))
                .and_then(|c| c.filter_operators.as_ref())
                .is_some_and(|ops| ops.iter().any(|o| filter_op_name(o) == "contains"));
            let list = target.properties.get(field).is_some_and(crate::families::filter_split::holds_a_list);
            (list && !declared).then_some(filter)
        }
        Expression::Logical { operands, .. } => operands.iter().find_map(|o| held_membership(o, target)),
        Expression::Not { expression } => held_membership(expression, target),
        _ => None,
    }
}

/// The two ways to keep a list membership the source cannot filter by, a
/// sentence each: the module declares `contains` for the field, or the
/// movement tests the walk's records after it, with `filter` and a function
/// of one record that holds the test as the WHERE writes it.
fn membership_remedies(test: &Expression, step: &EdgeStep, target: &PositionSchema) -> String {
    let Expression::Compare { left, .. } = test else { return String::new() };
    let (Expression::Property { property_type_id: field, .. } | Expression::EdgeProperty { property_type_id: field, .. }) = left.as_ref() else { return String::new() };
    // A test kept after a limited walk would be applied to the records the
    // LIMIT took, not to all of them: a different answer.
    if let Some(limit) = step.cardinality.as_ref().and_then(|c| c.limit) {
        let n = movement_parser::util::js::number_to_string(limit.0);
        return format!(" Only a module that declares `contains` for `{field}` can filter by it. The test cannot be kept after this walk instead: its 'LIMIT {n}' would take {n} records before the test, not {n} that pass it.");
    }
    let declare = format!(" Either the module declares `contains` for `{field}`, so the source filters by it.");
    let Some(alias) = step.alias.as_deref() else { return declare };
    let written = crate::families::filter_split::spell_on(test, Some(alias), Some(target));
    format!("{declare} Or the walk leaves the test out of its WHERE, and its records are kept after it with `filter(…, ({alias}) => {written})`.")
}

/// Whether the source can read every list membership in a hop's WHERE:
/// each `contains` tests a field of the landed record, the field on its left.
/// A list read on through a field (`d.Meta.Labels`), off an earlier hop's
/// record, or held or written by the movement (a name in scope is a
/// variable) is the engine's to test, so the engine does not send the WHERE
/// (movement-engine order_limit.rs `membership_on_fields`).
pub(crate) fn membership_on_fields(typing: &Typing, filter: &Expression) -> bool {
    let each = |e: &Expression| membership_on_fields(typing, e);
    match filter {
        Expression::Compare { op: FilterOperator::Contains, left, right } => {
            let field = match left.as_ref() {
                Expression::Property { field_only: true, .. } | Expression::EdgeProperty { field_only: true, .. } => true,
                Expression::Property { property_type_id: name, .. } | Expression::EdgeProperty { property_type_id: name, .. } => {
                    typing.scalar_type(name).is_none() && !typing.env.name_in_scope(name)
                }
                _ => false,
            };
            field && each(right)
        }
        Expression::Compare { left, right, .. } | Expression::Arithmetic { left, right, .. } => each(left) && each(right),
        Expression::Logical { operands, .. } => operands.iter().all(each),
        Expression::Not { expression } | Expression::Negate { expression } => each(expression),
        Expression::Conditional { condition, then, else_ } => each(condition) && each(then) && each(else_),
        Expression::At { expression, index } => each(expression) && each(index),
        Expression::Concat { parts } => parts.iter().all(each),
        Expression::List { elements } => elements.iter().all(|e| match e {
            ListElement::Expression(e) => each(e),
            ListElement::Spread(spread) => each(&spread.expression),
        }),
        _ => true,
    }
}

/// `collectFilterPredicates`: the (field, operator) pairs a hop WHERE
/// constrains directly, walked through boolean structure.
fn collect_filter_predicates(expr: &Expression) -> Vec<(String, (&'static str, &'static str))> {
    let mut out = Vec::new();
    fn visit(e: &Expression, out: &mut Vec<(String, (&'static str, &'static str))>) {
        match e {
            Expression::Compare { op, left, right } => {
                if let Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. } = &**left {
                    out.push((property_type_id.clone(), filter_op(*op)));
                }
                visit(left, out);
                visit(right, out);
            }
            Expression::Logical { operands, .. } => operands.iter().for_each(|o| visit(o, out)),
            Expression::Not { expression } => visit(expression, out),
            Expression::Conditional { condition, then, else_ } => {
                visit(condition, out);
                visit(then, out);
                visit(else_, out);
            }
            _ => {}
        }
    }
    visit(expr, &mut out);
    out
}

/// `isPurePredicate`: every node is one the shared filter unit evaluates
/// with no adapter, no AI and no walk.
pub fn is_pure_predicate(expr: &Expression) -> bool {
    predicate_of(expr, &|_| false)
}

/// Whether the name a filter calls is a plugin, and if so whether it declares
/// itself pure; `None` when the name is no plugin.
pub type PluginPurity<'a> = &'a dyn Fn(&str) -> Option<bool>;

/// Whether a listen's filter or a wait's WHERE can be judged on each
/// arrival: `is_pure_predicate`, and a call too when what it calls gives the
/// same answer for the same arguments and its arguments are judged alike,
/// a fold over what is judged alike (`count(o.Tags)`), which fetches
/// nothing, and a record written in place of members judged alike. None of
/// these is ever pushed down to a module, so pushdown keeps
/// `is_pure_predicate`. The engine's judge evaluates exactly these
/// (crates/movement-engine/tests/judged_folds.rs holds the two together).
pub fn is_judgeable_predicate(expr: &Expression, purity: PluginPurity) -> bool {
    predicate_of(expr, &|call| match call {
        Expression::Function { fn_, args } => impurity_of(fn_, purity).is_none() && args.iter().all(|arg| is_judgeable_predicate(arg, purity)),
        Expression::Aggregate { fn_, expression, .. } => folds_a_value(*fn_) && is_judgeable_predicate(expression, purity),
        // A record written in place (a plugin's options) is judged as a list is: by its members.
        Expression::Object { entries } => entries.iter().all(|entry| match entry {
            ObjectMember::Entry { value, .. } => is_judgeable_predicate(value, purity),
            ObjectMember::Spread(s) => is_judgeable_predicate(&s.expression, purity),
        }),
        _ => false,
    })
}

/// A fold a run computes from the value alone: no model, and none retired
/// in 0.17 (the run refuses those).
fn folds_a_value(fn_: AggregationFunction) -> bool {
    match fn_ {
        AggregationFunction::First | AggregationFunction::Last | AggregationFunction::Only | AggregationFunction::Count | AggregationFunction::Join | AggregationFunction::Collect => true,
        AggregationFunction::Sum | AggregationFunction::Avg | AggregationFunction::Min | AggregationFunction::Max | AggregationFunction::Sort | AggregationFunction::Llm => false,
    }
}

/// The pure-predicate shape, a call or a fold admitted as `call` says.
fn predicate_of(expr: &Expression, call: &dyn Fn(&Expression) -> bool) -> bool {
    let each = |e: &Expression| predicate_of(e, call);
    match expr {
        Expression::Traverse { steps, expression, .. } => steps.is_empty() && each(expression),
        Expression::Static { .. } | Expression::Property { .. } | Expression::EdgeProperty { .. } | Expression::AliasRef { .. } | Expression::Meta { .. } => {
            true
        }
        Expression::List { elements } => elements.iter().all(|e| match e {
            ListElement::Expression(e) => each(e),
            ListElement::Spread(s) => each(&s.expression),
        }),
        Expression::Compare { left, right, .. } | Expression::Arithmetic { left, right, .. } => each(left) && each(right),
        Expression::Logical { operands, .. } => operands.iter().all(each),
        Expression::Not { expression } | Expression::Negate { expression } => each(expression),
        Expression::Concat { parts } => parts.iter().all(each),
        Expression::Conditional { condition, then, else_ } => each(condition) && each(then) && each(else_),
        Expression::At { expression, index } => each(expression) && each(index),
        // A field of a call's answer is judged as the call is.
        Expression::Field { expression, .. } => each(expression),
        // A record written in place is judged on arrival and never sent: the
        // engine's pushdown reads no record (movement-engine filter.rs
        // `leaf_reads`), so only the judge's rule admits one.
        Expression::Function { .. } | Expression::Aggregate { .. } | Expression::Object { .. } => call(expr),
        // The removed `ai(…)` is refused by its own rule
        // (`values::AI_REMOVED`), once: only what its prompt reads is judged.
        Expression::Llm { prompt_expression, .. } => prompt_expression.as_deref().is_none_or(each),
        _ => false,
    }
}

/// Why a call in a filter cannot be judged on each arrival, in words after
/// its name; `None` when it can: a built-in that declares no effect (no
/// clock, no draw at random, no model, no source read), or a plugin that
/// declares itself pure.
pub fn impurity_of(fn_: &str, purity: PluginPurity) -> Option<String> {
    if let Some(pure) = purity(fn_) {
        return (!pure).then(|| "does not declare itself pure, so its answer to the same value could change from one arrival to the next".to_string());
    }
    let Some(builtin) = crate::types::stdlib::builtin_under(&fn_.to_ascii_uppercase()) else {
        return Some("is neither a built-in nor a plugin this program imports, and only a run calls anything else".to_string());
    };
    let effects = builtin.effects;
    if matches!(builtin.returns, crate::types::stdlib::Returns::Never) {
        Some("fails the run, and a filter cannot fail: it answers yes or no for each arrival".to_string())
    } else if effects.now {
        Some("reads the clock".to_string())
    } else if effects.random {
        Some("draws at random from the run's seed".to_string())
    } else if effects.ai {
        Some("calls a model".to_string())
    } else if let Some(source) = effects.reads.first() {
        Some(format!("reads {source}"))
    } else {
        None
    }
}

/// A callee that cannot be judged on each arrival, as the program spells
/// it, and why.
pub fn unjudgeable_callee(fn_: &str, purity: PluginPurity) -> Option<(String, String)> {
    let why = impurity_of(fn_, purity)?;
    let spelled = if purity(fn_).is_some() { fn_.to_string() } else { movement_parser::surface::table::spell(fn_) };
    Some((spelled, why))
}

/// The first call in `expr` that cannot be judged on each arrival, as the
/// program spells it, and why.
pub fn unjudgeable_call(expr: &Expression, purity: PluginPurity) -> Option<(String, String)> {
    if let Expression::Function { fn_, .. } = expr
        && let Some(found) = unjudgeable_callee(fn_, purity)
    {
        return Some(found);
    }
    crate::families::values::sub_expressions(expr).into_iter().find_map(|e| unjudgeable_call(e, purity))
}

/// Whether `expr` calls a plugin, which the host answers.
pub fn asks_host(expr: &Expression, purity: PluginPurity) -> bool {
    matches!(expr, Expression::Function { fn_, .. } if purity(fn_).is_some())
        || crate::families::values::sub_expressions(expr).into_iter().any(|e| asks_host(e, purity))
}

/// Called by the type core for each `@key` read (`checkMetaKey`).
pub fn observe_meta(typing: &mut Typing, key: &str) {
    if META_KEYS.contains(&key) || crate::families::claims::report_acting_user_retired(typing, key) {
        return;
    }
    let closest = closest_by_edit_distance(key, META_KEYS);
    typing.report(
        codes::META_UNKNOWN_KEY,
        format!("'@{key}' isn't a known meta field.{}", closest.map_or(String::new(), |c| format!(" Did you mean '@{c}'?"))),
    );
}

/// `MOVEMENT_META_KEYS`, in the TypeScript's order (the first closest wins).
const META_KEYS: &[&str] = &["current_date", "current_timestamp"];

/// `didYouMean`: ` — did you mean 'x'?` when a close candidate exists.
pub fn did_you_mean(value: &str, candidates: &[&str]) -> String {
    closest_by_edit_distance(value, candidates).map_or(String::new(), |c| format!(" — did you mean '{c}'?"))
}

/// `closestByEditDistance`, over UTF-16 units as the TypeScript counts.
pub fn closest_by_edit_distance<'a>(value: &str, candidates: &[&'a str]) -> Option<&'a str> {
    let units = movement_parser::util::form::units_vec(value);
    let mut best: Option<(&'a str, usize, usize)> = None;
    for candidate in candidates {
        let other = movement_parser::util::form::units_vec(candidate);
        let distance = edit_distance(&units, &other);
        if best.is_none_or(|(_, d, _)| distance < d) {
            best = Some((candidate, distance, other.len()));
        }
    }
    let (best, distance, best_len) = best?;
    let threshold = 2.max(units.len().max(best_len) / 3);
    if distance <= threshold || value.contains(best) || best.contains(value) {
        return Some(best);
    }
    None
}

fn edit_distance(a: &[u16], b: &[u16]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        curr[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            curr[j] = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev.clone_from(&curr);
    }
    prev[b.len()]
}

// ── Path heads (`checkPathHead`, and the walk each block, lazy entry and
// awaited head types its hops with) ──

/// The names `expr` reads a record through, as an alias is read: a bare
/// name, and the root of a dotted read or a walk.
pub(crate) fn alias_reads(expr: &Expression) -> Vec<&str> {
    match expr {
        Expression::AliasRef { name } | Expression::Property { property_type_id: name, field_only: false } | Expression::EdgeProperty { property_type_id: name, field_only: false } => {
            vec![name.as_str()]
        }
        Expression::Traverse { alias_root: Some(root), .. } => vec![root.as_str()],
        other => crate::families::values::sub_expressions(other).into_iter().flat_map(alias_reads).collect(),
    }
}

/// What walks a head: a block, run once per record it lands on, or a wait.
#[derive(Clone, Copy)]
pub enum HeadUse {
    Block,
    Wait,
}

/// Where a head's walk went: each hop alias's landing, and the last.
pub struct HeadWalk {
    pub locals: indexmap::IndexMap<String, Option<Position>>,
    pub landed: Option<Position>,
    pub last_edge_schema: Option<EdgeSchema>,
    /// The last edge walked, and the record it was walked off.
    pub last_edge: Option<String>,
    pub last_source: Option<Position>,
    pub ordering: CollectionOrder,
}

impl crate::checker::Checker<'_> {
    /// The hops a head walks (`parsed.steps` of its probe), when it parses to
    /// a plain hop chain.
    pub(crate) fn head_steps(head: &PathHead) -> Option<Vec<TraversalStep>> {
        match crate::slots::expression_of_text(&Self::head_text(head)).ok()? {
            Expression::Traverse { steps, .. } => Some(steps),
            _ => None,
        }
    }

    /// A head's hops written as an expression, the steps read from it.
    fn head_text(head: &PathHead) -> String {
        let root = match &head.root {
            None => String::new(),
            Some(PathRoot::Name { name }) => crate::families::names::spell_name(name),
            Some(PathRoot::Expression { .. }) => "__movement_expression_root__".to_string(),
        };
        format!("{root}{}.`__movement_head_probe__`", head.hops_raw)
    }

    /// `rootValueType`: what a head's root holds on the value plane.
    fn head_root_value_type(&self, head: &PathHead, scope: ScopeId) -> Option<Ty> {
        match &head.root {
            Some(PathRoot::Expression { expr }) => self.type_of_slot(expr, scope).and_then(|(_, ty, _)| ty),
            Some(PathRoot::Name { name }) => {
                let types = self.symbol_types(name, scope)?;
                if types.pos.is_some() {
                    return None;
                }
                // Walking a held tuple reads it as the list of records it
                // widens to, its members joined by the union rule.
                crate::types::field::widen_tuples_joining(types.field.clone())
            }
            None => None,
        }
    }

    fn symbol_types(&self, name: &str, scope: ScopeId) -> Option<&SymbolTypes> {
        match self.scopes.resolve(scope, name) {
            Resolution::Found(id) => Some(&self.scopes.symbol(id).types),
            _ => None,
        }
    }

    /// `rootType`: where a head's walk starts.
    pub(crate) fn head_root_type(&self, head: &PathHead, scope: ScopeId) -> Option<Position> {
        let symbol_pos = match &head.root {
            Some(PathRoot::Name { name }) => match self.scopes.resolve(scope, name) {
                Resolution::Found(id) => self.scopes.symbol(id).types.pos.clone().or_else(|| self.nodes.walk_root(id)),
                _ => None,
            },
            _ => None,
        };
        symbol_pos.or_else(|| record_head_position(self.head_root_value_type(head, scope).as_ref()))
    }

    /// `reportHeadOffMaybeAbsent`: a block, or a wait, whose head walks off a
    /// root that may hold no record (an `extractOne` answer, a `match` that
    /// found nothing, an unguarded pick, `rows[0]`) is refused: the run fails
    /// at the head when the record is absent.
    pub fn report_head_off_maybe_absent(&mut self, head: &PathHead, scope: ScopeId, walked_by: HeadUse) {
        if Self::head_steps(head).is_none_or(|steps| steps.is_empty()) || self.head_root_type(head, scope).is_none() {
            return;
        }
        let held_maybe_absent = |ty: Option<Ty>| matches!(ty, Some(Ty::MaybeAbsent(of)) if matches!(&*of, Ty::Record(Some(_))));
        let (spelled, guard) = match &head.root {
            Some(PathRoot::Name { name }) => {
                let Some(types) = self.symbol_types(name, scope) else { return };
                let may_be_absent = match &types.pos {
                    Some(position) => matches!(position, Position::MaybeEmpty(_)),
                    None => held_maybe_absent(types.field.clone()),
                };
                if !may_be_absent {
                    return;
                }
                (name.clone(), format!("if ({name} != null) {{ … }}"))
            }
            // A wait off an expression is MOV_HEAD_NEEDS_A_NAME's.
            Some(PathRoot::Expression { .. }) if matches!(walked_by, HeadUse::Wait) => return,
            Some(PathRoot::Expression { expr }) => {
                if !held_maybe_absent(self.head_root_value_type(head, scope)) {
                    return;
                }
                (expr.raw.trim().to_string(), format!("x = {}', then 'if (x != null) {{ … }}", expr.raw.trim()))
            }
            None => return,
        };
        let message = match walked_by {
            HeadUse::Block => format!("'{spelled}' may be absent, and a block's walk off a record that is not there fails the run rather than running zero times. Guard the walk: '{guard}'."),
            HeadUse::Wait => format!("'{spelled}' may be absent, and a wait off a record that is not there fails the run rather than waiting. Guard the wait: '{guard}'."),
        };
        self.report(codes::ABSENT_REQUIRED, message, head.span);
    }

    /// `checkPathHead`'s MOV_HEAD_NOT_A_POSITION: a hop off a root whose value
    /// type is known and holds no record.
    pub fn report_head_not_a_position(&mut self, head: &PathHead, scope: ScopeId) {
        let Some(root) = &head.root else { return };
        if Self::head_steps(head).is_none() {
            return;
        }
        let Some(value) = self.head_root_value_type(head, scope) else { return };
        if holds_records(Some(&value)) {
            return;
        }
        let spelled = match root {
            PathRoot::Name { name } => crate::families::names::spell_name(name),
            PathRoot::Expression { expr } => expr.raw.clone(),
        };
        if let Ty::HeldRecord(fields) = crate::types::field::strip_absent(&value) {
            let read = HeldRead { spelled: format!("'{spelled}'"), subject: spelled.clone(), holder: None, held: fields };
            let message = format!(
                "'{spelled}' is {}, not the record, and a value has no edges to walk: {}",
                spell_type(&Ty::HeldRecord(fields.clone())),
                read.live_walk(head.hops_raw.trim())
            );
            self.report(codes::WALK_OFF_HELD_RECORD, message, head.span);
            return;
        }
        self.report(
            codes::HEAD_NOT_A_POSITION,
            format!(
                "'{spelled}' is {}, and a hop walks from a POSITION — there is nothing here to hop from. A head starts at a record, an extraction's result, or a list of them ('found = MAP(pieces, (p) => {{ return extract … }})'); read a value with the value functions instead.",
                spell_type(&value)
            ),
            head.span,
        );
    }

    /// `slotTyping(scope, head.span).walkSteps(rootType, steps)`: types the
    /// head's hops, reporting what the walk reports.
    pub fn walk_head(&mut self, head: &PathHead, scope: ScopeId, awaited: bool) -> Option<HeadWalk> {
        let steps = Self::head_steps(head)?;
        self.walk_head_steps(head, &steps, scope, awaited)
    }

    /// `walk_head` over `steps` in place of the hops `head` writes: a listen
    /// walks its own without what its WHERE refuses on its own account.
    pub(crate) fn walk_head_steps(&mut self, head: &PathHead, steps: &[TraversalStep], scope: ScopeId, awaited: bool) -> Option<HeadWalk> {
        self.walk_steps_of(head, steps, scope, awaited, Vec::new())
    }

    /// A listen's walk: its hops at `unfetched` fetched by nothing (judged on
    /// each arrival).
    pub(crate) fn walk_listen_steps(&mut self, head: &PathHead, steps: &[TraversalStep], scope: ScopeId, unfetched: Vec<usize>) -> Option<HeadWalk> {
        self.walk_steps_of(head, steps, scope, true, unfetched)
    }

    fn walk_steps_of(&mut self, head: &PathHead, steps: &[TraversalStep], scope: ScopeId, awaited: bool, unfetched: Vec<usize>) -> Option<HeadWalk> {
        let start = self.head_root_type(head, scope)?;
        let recorded_start = self.recording().then(|| start.clone());
        let (walk, diagnostics, watchable, landings, observed, plugin_calls) = {
            let env = self.typing_env(scope);
            let mut typing = Typing::new(&env, head.span);
            typing.observed = self.observing();
            typing.unfetched_hops = unfetched;
            typing.lone_records = movement_parser::catalog::plugin_signature::lone_record_arguments(&Self::head_text(head));
            typing.step_root = match &head.root {
                Some(PathRoot::Name { name }) => Some(crate::families::names::spell_name(name)),
                _ => None,
            };
            let landed = typing.walk_steps(Some(start.clone()), steps, awaited);
            let last_source = match typing.last_landings.len() {
                0 | 1 => Some(start),
                n => typing.last_landings[n - 2].clone(),
            };
            let walk = HeadWalk {
                locals: typing.locals.clone(),
                landed,
                last_edge_schema: typing.last_edge_schema.clone(),
                last_edge: typing.last_ordering_edge.clone(),
                last_source,
                ordering: typing.last_ordering,
            };
            let landings = recorded_start.is_some().then(|| typing.last_landings.clone());
            (walk, std::mem::take(&mut typing.diagnostics), std::mem::take(&mut typing.watchable_reads), landings, typing.observed.take(), typing.plugin_calls.drain())
        };
        if let (Some(start), Some(landings)) = (recorded_start, landings) {
            self.record_landings(head.span, &start, &landings);
        }
        self.record_observed(head.span, scope, observed);
        self.effects.note_watchable_reads(&watchable);
        let mut diagnostics = diagnostics;
        head_fixes(head, &mut diagnostics);
        for diagnostic in diagnostics {
            self.push(diagnostic);
        }
        self.judge_plugin_calls(plugin_calls, scope, head.span);
        Some(walk)
    }

    /// Gives each hop alias declared in `landing` the position its hop landed on.
    pub fn type_hop_aliases(&mut self, landing: ScopeId, aliases: &[String], walk: Option<&HeadWalk>) {
        let Some(walk) = walk else { return };
        for alias in aliases {
            if let Some(Some(pos)) = walk.locals.get(alias) {
                self.set_types(landing, alias, SymbolTypes { pos: Some(pos.clone()), ..SymbolTypes::default() });
            }
        }
    }
}

impl crate::checker::Checker<'_> {
    /// `positionFromTypeRefStrict`, the reporting half: a written parameter
    /// type naming a position its graph's schema does not have.
    pub(crate) fn report_param_position(&mut self, type_: &movement_parser::ast::ParamTypeRef, scope: ScopeId, used: &WalkUse<'_>) -> WrittenType {
        use movement_parser::ast::ParamTypeRef;
        match type_ {
            ParamTypeRef::Name(reference) => self.report_param_reference(reference, scope, true, used),
            ParamTypeRef::Union(union) => {
                for member in &union.members {
                    self.report_param_reference(member, scope, false, used);
                }
                WrittenType::default()
            }
            ParamTypeRef::Value(_) => WrittenType::default(),
        }
    }

    /// One written address of a parameter type. `bracketed` says its span
    /// holds the type's `<` and `>`: the whole type's does, a union member's
    /// does not (the union's brackets stand around all its members).
    /// A type's address is typed once, wherever it is first needed, and said
    /// here, where it is written (`kept_address`); a test's is the test's
    /// own, typed and said here.
    pub(crate) fn report_param_reference(&mut self, reference: &movement_parser::ast::TypeRef, scope: ScopeId, bracketed: bool, used: &WalkUse<'_>) -> WrittenType {
        if reference.hops_raw.is_none() && reference.position.is_none() {
            return WrittenType::default();
        }
        let address = Address { reference, bracketed, used };
        let typed = match used {
            WalkUse::Type | WalkUse::Borrow if reference.hops_raw.is_some() => self.kept_address_to_say(&address, scope),
            _ => self.typed_address(&address, scope),
        };
        let Some(typed) = typed else { return WrittenType::default() };
        if let Some(unsaid) = typed.unsaid {
            self.push_typed(unsaid.diagnostics);
            let mut calls = unsaid.calls;
            self.judge_plugin_calls(calls.drain(), scope, reference.span);
        }
        WrittenType { graph: None, refused: typed.refused, landed: typed.landed }
    }

    /// What `reference`'s address lands on, as its one typing found it: kept
    /// here the first time it is needed, by the place it is written or by a
    /// reading of it, and read from here ever after. Kept only once its name
    /// holds what it names: a name bound further down is read again when it
    /// is bound.
    pub(crate) fn kept_address(&self, reference: &movement_parser::ast::TypeRef, scope: ScopeId, bracketed: bool) -> Landing {
        self.kept(&Address { reference, bracketed, used: &WalkUse::Type }, scope)
    }

    /// `kept_address` of the record a borrowed type reads its field off
    /// (`WalkUse::Borrow`): `reference` is its address alone.
    pub(crate) fn kept_borrowed_record(&self, reference: &movement_parser::ast::TypeRef, scope: ScopeId) -> Landing {
        self.kept(&Address { reference, bracketed: false, used: &WalkUse::Borrow }, scope)
    }

    /// `kept_address` for a written type of either use a type is kept for.
    fn kept(&self, address: &Address<'_>, scope: ScopeId) -> Landing {
        let at = self.written_at(address.reference.span, scope);
        if let Some(kept) = self.addresses.borrow().get(&at) {
            return Landing { landed: kept.landed.clone(), refused: kept.refused };
        }
        let Some(typed) = self.typed_address(address, scope) else { return Landing::default() };
        let landing = Landing { landed: typed.landed.clone(), refused: typed.refused };
        self.addresses.borrow_mut().insert(at, typed);
        landing
    }

    /// `kept_address`, with what its typing said and the host calls it
    /// found, for the place it is written to say once. A walk made only to
    /// learn types says nothing, so it leaves them for the walk that says.
    fn kept_address_to_say(&mut self, address: &Address<'_>, scope: ScopeId) -> Option<KeptAddress> {
        let Landing { landed, refused } = self.kept(address, scope);
        let at = self.written_at(address.reference.span, scope);
        let unsaid = match self.type_only {
            0 => self.addresses.borrow_mut().get_mut(&at)?.unsaid.take(),
            _ => None,
        };
        Some(KeptAddress { landed, refused, unsaid })
    }

    /// A listen's block's parameter is written as the listen's path: the
    /// listen's own walk types it, and says what it says, so what it lands
    /// on is kept here for every reading of the parameter.
    pub(crate) fn keep_listen_landing(&self, path: &movement_parser::ast::PathHead, scope: ScopeId, landed: Option<Position>) {
        let at = self.written_at(path.span, scope);
        let before = self.addresses.borrow_mut().insert(at, KeptAddress { refused: landed.is_none(), landed, unsaid: None });
        debug_assert!(before.is_none(), "a listen's landing was kept over an address already typed at its path: a reading of the block's parameter typed it before the listen's own walk did");
    }

    /// Where a type is written: its file, by the outermost scope of a place
    /// reading it, and its span there.
    fn written_at(&self, span: movement_parser::ast::Span, scope: ScopeId) -> WrittenAt {
        let file = self.scopes.chain(scope).last().unwrap_or(scope);
        (file, [span.start.line, span.start.col, span.end.line, span.end.col])
    }

    /// One written address, typed: every step of the one method, said into
    /// what it answers rather than to the program, so a reading may type it
    /// first. `None` where its name holds nothing yet.
    fn typed_address(&self, address: &Address<'_>, scope: ScopeId) -> Option<KeptAddress> {
        let Address { reference, used, .. } = *address;
        let Resolution::Found(id) = self.scopes.resolve(scope, &reference.graph) else { return None };
        let mut unsaid = Unsaid::default();
        let symbol = self.scopes.symbol(id);
        // Refused by the adapter step, which says why (`check_param_source`).
        if symbol.kind == crate::scope::SymbolKind::Adapter {
            return Some(unsaid.refused());
        }
        if symbol.kind == crate::scope::SymbolKind::Shape {
            let graph = &reference.graph;
            let walk = crate::binding_types::WrittenWalk::of(reference);
            let first_hop = walk.steps().unwrap_or_default().into_iter().find_map(|step| match step {
                TraversalStep::Edge(edge) => Some(edge.edge_type_id),
                _ => None,
            });
            let own_name = first_hop.as_deref() == Some(graph.as_str());
            let name = reference.position.as_deref().unwrap_or("name");
            let message = match used {
                // A nested node is an edge of the node, so its record type is
                // a walk off the node's own record, tested as it is typed.
                WalkUse::Type | WalkUse::Borrow | WalkUse::Test { .. } if !own_name => return Some(self.declared_node_address(address, id, scope, unsaid)),
                WalkUse::Type | WalkUse::Borrow => self.own_name_hop(id, ""),
                WalkUse::Test { subject } => format!(
                    "'{graph}' is a declared node — it IS the record it describes, so there is nothing to hop through: write '{}'. Its nested nodes are edges you traverse off the value instead ('{subject}-[x:{}]->')",
                    self.code(&format!("{subject} IS <{}>", crate::families::names::spell_name(graph))),
                    crate::families::names::spell_name(name)
                ),
            };
            unsaid.diagnostics.push(Diagnostic::error(codes::SHAPE_HOP_RETIRED, message, reference.span));
            return Some(unsaid.refused());
        }
        let instance = match &symbol.types.pos {
            Some(Position::Meta { instance }) => Some(instance.clone()),
            _ => None,
        };
        if let Some(hops) = &reference.hops_raw {
            unsaid.diagnostics.extend(Self::meta_hops_in_type_ref(hops, reference.span));
            // A test's pins are said after its hop, and refuse nothing.
            if let (WalkUse::Type | WalkUse::Borrow, Some(instance)) = (used, &instance) {
                unsaid.diagnostics.extend(crate::families::values::address_pins(instance, hops, reference.span));
            }
        }
        let refused = unsaid.diagnostics.iter().any(Diagnostic::is_error);
        let Some(instance) = instance else {
            // A walk off a record, as a body's walk off it is typed. A test
            // writes its one plain hop as the type it names (`IsType`).
            let hops = reference.hops_raw.clone().or_else(|| reference.position.as_deref().map(|edge| format!("-[:{}]->", crate::families::names::spell_name(edge))));
            let walked = movement_parser::ast::TypeRef { hops_raw: hops, position: None, ..reference.clone() };
            return Some(match walked.hops_raw.is_some() && !refused && self.walks_off(&walked, scope) {
                true => self.walk_address(&Address { reference: &walked, ..*address }, scope, unsaid),
                false => KeptAddress { landed: None, refused, unsaid: Some(unsaid) },
            });
        };
        let named = reference.hops_raw.as_deref().map_or(reference.position.clone(), crate::types::event_address::single_hop_edge);
        let name_among = match used {
            WalkUse::Borrow => crate::types::position::type_borrowed_by,
            WalkUse::Type | WalkUse::Test { .. } => crate::types::position::type_name_in,
        };
        if let Some(name) = &named
            && let crate::types::position::TypeName::Ambiguous(ambiguity) = name_among(&instance.schema, name)
        {
            if !refused {
                unsaid.diagnostics.push(Diagnostic::error(codes::TYPE_NAME_AMBIGUOUS, ambiguity.message(&instance.schema, &reference.graph), reference.span));
            }
            return Some(unsaid.refused());
        }
        if refused {
            return Some(unsaid.refused());
        }
        if let Some(hops) = &reference.hops_raw {
            return Some(match crate::types::event_address::is_longer_walk(hops) {
                true => self.walk_address(address, scope, unsaid),
                false => self.one_hop_address(address, &instance, scope, unsaid),
            });
        }
        let Some(position) = &reference.position else { return Some(unsaid.typed(None)) };
        if crate::types::position::type_name_in(&instance.schema, position).key().is_none() {
            let available = crate::types::position::written_type_names(&instance.schema);
            let message = format!("'{}' has no position type '{position}'{}", reference.graph, it_has(&available));
            unsaid.diagnostics.push(Diagnostic::error(codes::UNKNOWN_POSITION, message, reference.span));
            return Some(unsaid.refused());
        }
        Some(unsaid.typed(None))
    }

    /// A type's one hop off its connection, typed as a walk's hop is: it
    /// lands where the same hop off the system does (`position_from_address`;
    /// a borrow's, `borrowed_landing`), and its WHERE is typed there. A
    /// test's says it now holds at run.
    fn one_hop_address(&self, address: &Address<'_>, instance: &crate::types::position::InstanceRef, scope: ScopeId, mut unsaid: Unsaid) -> KeptAddress {
        let Address { reference, bracketed, used } = *address;
        let hops = reference.hops_raw.as_deref().unwrap_or_default();
        let step = one_hop(hops);
        if let Some(message) = step.as_ref().and_then(|step| self.type_where_foreign(std::slice::from_ref(step), scope)) {
            unsaid.diagnostics.push(Diagnostic::error(codes::TYPE_WHERE_NOT_LITERAL, message, reference.span));
            return unsaid.refused();
        }
        let landing = match used {
            WalkUse::Borrow => step.as_ref().and_then(|step| crate::types::position::borrowed_landing(instance, &step.edge_type_id)),
            WalkUse::Type | WalkUse::Test { .. } => crate::types::event_address::position_from_address(instance, hops),
        };
        let named = step.as_ref().map(|step| step.edge_type_id.clone());
        let (Some(landing), Some(step)) = (landing, step) else {
            if let (WalkUse::Borrow, Some(name)) = (used, &named) {
                let message = crate::types::position::borrow_absence(&instance.schema, &reference.graph, name);
                unsaid.diagnostics.push(Diagnostic::error(codes::BORROW_UNKNOWN_ROOT, message, reference.span));
                return unsaid.refused();
            }
            let absence = crate::types::event_address::address_absence(instance, hops);
            // Offered, never safe: the meaning may change (`address_absence`).
            // A test's span holds its subject too, so it is offered none.
            let fix = absence.replacement.filter(|_| matches!(used, WalkUse::Type)).map(|address| {
                let text = if bracketed { format!("<{address}>") } else { address };
                serde_json::json!({ "edits": [{ "span": reference.span, "text": text }] })
            });
            unsaid.diagnostics.push(Diagnostic { fix, ..Diagnostic::error(codes::UNKNOWN_POSITION, absence.message, reference.span) });
            return unsaid.refused();
        };
        {
            let env = self.typing_env(scope);
            let mut typing = Typing::new(&env, reference.span);
            typing.hop_landing(&step, Some(&landing));
            unsaid.diagnostics.extend(std::mem::take(&mut typing.diagnostics));
            unsaid.calls = std::mem::take(&mut typing.plugin_calls);
        }
        let refused = unsaid.diagnostics.iter().any(Diagnostic::is_error);
        if let WalkUse::Test { .. } = used {
            let mut warning = Diagnostic::error(
                codes::IS_WHERE_MATCHES,
                "Since 0.18.2 this test holds at run of a record the same hop lands on, its WHERE satisfied; from 0.13.0 to 0.18.1 it held of none, so its arm never ran".to_string(),
                reference.span,
            );
            warning.severity = Some(Severity::Warning);
            unsaid.diagnostics.push(warning);
            unsaid.diagnostics.extend(crate::families::values::address_pins(instance, hops, reference.span));
        }
        match refused {
            true => unsaid.refused(),
            false => unsaid.typed(Some(landing)),
        }
    }
}

/// A written address and what it is for: the one method's subject.
#[derive(Clone, Copy)]
struct Address<'a> {
    reference: &'a movement_parser::ast::TypeRef,
    /// Whether its span holds the type's `<` and `>`: the whole type's
    /// does, a union member's does not (the union's brackets stand around
    /// all its members).
    bracketed: bool,
    used: &'a WalkUse<'a>,
}

/// Where a type is written (`Checker::written_at`).
pub(crate) type WrittenAt = (ScopeId, [usize; 4]);

/// A written address as its one typing found it: what it lands on, none
/// where it is refused, and what the typing said until it is said.
pub(crate) struct KeptAddress {
    landed: Option<Position>,
    refused: bool,
    /// None once said, and for a listen's block's parameter, whose listen
    /// says its own.
    unsaid: Option<Unsaid>,
}

/// What an address's typing said, and the host calls it found, for the
/// place the type is written to say and judge.
#[derive(Default)]
pub(crate) struct Unsaid {
    diagnostics: Vec<Diagnostic>,
    calls: crate::families::plugin_calls::PendingPluginCalls,
}

impl Unsaid {
    fn refused(self) -> KeptAddress {
        KeptAddress { landed: None, refused: true, unsaid: Some(self) }
    }

    fn typed(self, landed: Option<Position>) -> KeptAddress {
        KeptAddress { landed, refused: false, unsaid: Some(self) }
    }
}

/// What a reading of a written address finds: what it lands on, and
/// whether it is refused.
#[derive(Default)]
pub(crate) struct Landing {
    pub landed: Option<Position>,
    pub refused: bool,
}

/// A union's member addressed by its action, as a type, its event by the
/// name it shows: `<gh-[e:`Event` WHERE e.action == "opened"]->>`.
fn address_source(instance: &str, event_shown: &str, (key, value): &(&str, &str)) -> String {
    let value = serde_json::to_string(value).expect("strings always serialise");
    format!("<{instance}-[e:`{event_shown}` WHERE e.{key} == {value}]->>")
}

/// The IS test a NARROWING message suggests: the first `action` option whose
/// narrowing of the union's own address carries what was asked for. An
/// event whose name stands for no one type is given no test to copy.
fn narrowing_example(u: &crate::types::position::UnionPosition, carrying: &[&String]) -> String {
    let fallback = format!("x IS <{}-[:`…` WHERE …]->>", u.instance.name);
    let Some(address) = &u.address else { return fallback };
    let Some(event_shown) = crate::types::position::name_written_for(&u.instance.schema, &address.event) else { return fallback };
    let action = u.instance.schema.positions.get(&address.event).and_then(|p| p.properties.get("action")).map(Ty::from_schema);
    let Some(Ty::Enum { options, .. }) = action else { return fallback };
    for option in options {
        let mut narrowing: Vec<(String, String)> = address.narrowing.iter().filter(|(k, _)| k != "action").cloned().collect();
        match address.narrowing.iter().position(|(k, _)| k == "action") {
            Some(at) => narrowing.insert(at.min(narrowing.len()), ("action".to_string(), option.clone())),
            None => narrowing.push(("action".to_string(), option.clone())),
        }
        let key = crate::types::event_address::event_address_key(&crate::types::event_address::EventAddress { event: address.event.clone(), narrowing });
        if carrying.iter().any(|v| **v == key) {
            let address = address_source(&u.instance.name, event_shown, &("action", option.as_str()));
            return format!("x IS {address}");
        }
    }
    fallback
}

// ── IS-test narrowing (`checkCondition`'s isTest case, `checkIf`'s
// elimination down the arms) ──

/// What the failed `IS` tests above an arm ruled out, per subject name: a
/// union's variants, or, for one of several records, each test's instance
/// and record type (`one_of_test`).
pub type RuledOut = indexmap::IndexMap<String, Vec<String>>;

/// The records a value may be one of, and whether it may be none.
struct OneOf {
    members: Vec<Position>,
    may_be_empty: bool,
}

impl OneOf {
    /// The members `<instance-[:position]->>` names.
    fn named(&self, instance: &crate::types::position::InstanceRef, position: &str) -> Vec<Position> {
        self.members.iter().filter(|member| is_member_named(member, &instance.name, position)).cloned().collect()
    }
}

/// A failed test of one of several records, as `RuledOut` keeps it.
fn one_of_test(instance: &crate::types::position::InstanceRef, position: &str) -> String {
    format!("{}\u{0}{position}", instance.name)
}

/// The member is a record of `position` in `instance`, or a narrowing of one.
fn is_member_named(member: &Position, instance: &str, position: &str) -> bool {
    matches!(member, Position::Position(record) if record.instance.name == instance && (record.position == position || record.narrows.as_deref() == Some(position)))
}


/// `ruledOutVariant`: the variant a failed test disproves, if any.
fn ruled_out_variant(type_: &movement_parser::lowering::condition::IsType, union: &crate::types::position::UnionPosition) -> Option<String> {
    let Some(hops) = &type_.hops_raw else { return type_.position.clone() };
    let test = crate::types::event_address::event_address_in(&union.instance, hops)?;
    let subject = union.address.clone().unwrap_or(crate::types::event_address::EventAddress { event: union.union.clone(), narrowing: Vec::new() });
    if subject.event != test.event {
        return None;
    }
    let merged = merge_pins(&subject.narrowing, &test.narrowing)?;
    let key = crate::types::event_address::event_address_key(&crate::types::event_address::EventAddress { event: test.event, narrowing: merged });
    union.variants.contains(&key).then_some(key)
}

/// A type test's one hop as the plain test of the type it lands on, by its
/// key (`type_landed_by`): what a true test proves the value is.
fn landed_as_type(instance: &crate::types::position::InstanceRef, graph: &str, hops: &str) -> Option<movement_parser::lowering::condition::IsType> {
    let key = crate::types::position::type_landed_by(&instance.schema, &crate::types::event_address::single_hop_edge(hops)?).key()?;
    Some(movement_parser::lowering::condition::IsType { graph: graph.to_string(), position: Some(key), hops_raw: None })
}

/// The `` `F` == "text" `` conjuncts of a type test's WHERE: each holds of
/// the value where the test does.
fn where_pins(hops: &str) -> Vec<(String, String)> {
    one_hop(hops).and_then(|step| step.expression_filter.map(|filter| crate::types::event_address::conjunct_pins(&filter))).unwrap_or_default()
}

/// A type test's hop as a walk lowers it; none for more than one hop.
fn one_hop(hops: &str) -> Option<EdgeStep> {
    let probe = format!("__movement_path_root__{}.`__movement_path_probe__`", hops.trim());
    let Expression::Traverse { steps, .. } = crate::slots::expression_of_text(&probe).ok()? else { return None };
    match <[TraversalStep; 1]>::try_from(steps) {
        Ok([TraversalStep::Edge(step)]) => Some(step),
        _ => None,
    }
}

/// What a written type is for: a type where it is written, or the type a
/// test of `subject` asks a record to be. The one method checks both, and a
/// test's type differs in these steps alone: its name was already resolved
/// where the condition reads it; a declared node's refusal names the
/// subject; its one hop is typed as a walk's hop is, the WHERE's choices
/// with it; and its walk's WHEREs must be ones a run can decide on the
/// record alone.
///
/// A borrowed type's record (`<pipeline-[:Deals]->` of
/// `<pipeline-[:Deals]->.Stage>`) is a type, read by these steps alone
/// otherwise: its one plain hop may also name a type only written to, whose
/// write shape lends the field, so a name is read among those types too;
/// and a hop that names no type is refused in a borrow's words.
pub(crate) enum WalkUse<'a> {
    Type,
    Borrow,
    Test { subject: &'a str },
}

/// What the one method found of a written type: what its name resolved
/// to, whether its address was refused, and the record its hops land on.
#[derive(Default)]
pub(crate) struct WrittenType {
    pub graph: Option<crate::scope::SymbolId>,
    pub refused: bool,
    pub landed: Option<Position>,
}

impl crate::checker::Checker<'_> {
    /// A test whose written type is a union holds of a record of any member
    /// of it. No record's type is a union's key, so 0.13.0 to 0.18.1 held it
    /// of none. Kept for 0.18.2 beside `IS_WHERE_MATCHES` and retired with it
    /// under the next compatibility key.
    fn warn_union_matches(&mut self, instance: &crate::types::position::InstanceRef, type_: &movement_parser::lowering::condition::IsType, span: movement_parser::ast::Span) {
        let written = match &type_.hops_raw {
            Some(hops) => landed_as_type(instance, &type_.graph, hops).and_then(|landed| landed.position),
            None => type_.position.clone(),
        };
        let schema = &instance.schema;
        let Some((union, members)) = written.as_deref().and_then(|key| schema.unions.as_ref()?.get_key_value(key)) else { return };
        let shown = |key: &str| {
            let union_shown = schema.union_display_names.as_ref().and_then(|names| names.get(key));
            union_shown.map_or_else(|| crate::types::position::shown_name(schema, key), String::as_str).to_string()
        };
        let listed: Vec<String> = members.iter().map(|member| shown(member)).collect();
        let mut warning = Diagnostic::error(
            codes::IS_UNION_MATCHES,
            format!(
                "Since 0.18.2 this test holds at run of a record of any member of {} ({}); from 0.13.0 to 0.18.1 it held of none, so its arm never ran",
                shown(union),
                listed.join(" | ")
            ),
            span,
        );
        warning.severity = Some(Severity::Warning);
        self.push(warning);
    }

    /// A type written as a walk, off the connection or the record its name
    /// holds: what the walk says where it is refused, and the record it
    /// lands on. A walk that lands on no record and says nothing is refused
    /// here, never left untyped. The type of a test is decided by a run on
    /// the record alone: its WHEREs must be ones a record and the key the
    /// check hands it can apply.
    fn walk_address(&self, address: &Address<'_>, scope: ScopeId, mut unsaid: Unsaid) -> KeptAddress {
        let walk = crate::binding_types::WrittenWalk::of(address.reference);
        let tested = matches!(address.used, WalkUse::Test { .. });
        let edges: Vec<EdgeStep> = walk.steps().unwrap_or_default().into_iter().filter_map(|step| match step {
            TraversalStep::Edge(edge) => Some(edge),
            _ => None,
        }).collect();
        let span = walk.span;
        let refuse = |mut unsaid: Unsaid, code: &str, message: String| {
            unsaid.diagnostics.push(Diagnostic::error(code, message, span));
            unsaid.refused()
        };
        // What the walk would say after is only the WHERE's undecided selection.
        if let Some(message) = self.type_where_foreign(&edges, scope) {
            return refuse(unsaid, codes::TYPE_WHERE_NOT_LITERAL, message);
        }
        if tested
            && let Some(earlier) = self.test_where_reads_earlier_hop(&edges, scope)
        {
            let message = format!("this test's last hop WHERE reads '{earlier}', an earlier hop of its walk, which the record the test is of cannot say: a type test's last hop decides on that record's own fields");
            return refuse(unsaid, codes::IS_WALK_WHERE_UNDECIDED, message);
        }
        let walked = self.walked_type(&walk, scope);
        let refused = walked.diagnostics.iter().any(Diagnostic::is_error);
        unsaid.diagnostics.extend(walked.diagnostics);
        unsaid.calls = walked.calls;
        let Some(landed) = walked.landed.filter(|_| !refused) else {
            if refused {
                return unsaid.refused();
            }
            return refuse(unsaid, codes::UNKNOWN_POSITION, format!("'<{}{}>' names no position", walk.graph, walk.hops.trim()));
        };
        if tested && let Some(shared) = self.earlier_where_the_key_does_not_carry(&walk, &landed, scope) {
            return refuse(unsaid, codes::IS_WALK_WHERE_UNDECIDED, shared.message());
        }
        unsaid.typed(Some(landed))
    }

    /// A record type written as a walk off a declared node (`<N-[:M]->>`):
    /// the walk starts at the node's own record and follows its nested
    /// nodes as edges, typed as a body's walk off a value of the node is.
    fn declared_node_address(&self, address: &Address<'_>, symbol: crate::scope::SymbolId, scope: ScopeId, mut unsaid: Unsaid) -> KeptAddress {
        let walk = crate::binding_types::WrittenWalk::of(address.reference);
        let steps = walk.steps().unwrap_or_default();
        let edges: Vec<EdgeStep> = steps.iter().filter_map(|step| match step {
            TraversalStep::Edge(edge) => Some(edge.clone()),
            _ => None,
        }).collect();
        if let Some(message) = self.type_where_foreign(&edges, scope) {
            unsaid.diagnostics.push(Diagnostic::error(codes::TYPE_WHERE_NOT_LITERAL, message, walk.span));
            return unsaid.refused();
        }
        let env = self.typing_env(scope);
        let mut typing = Typing::new(&env, walk.span);
        typing.address = true;
        let landed = typing.walk_steps(self.declared_root(symbol), &steps, false);
        unsaid.diagnostics.extend(std::mem::take(&mut typing.diagnostics));
        unsaid.calls = std::mem::take(&mut typing.plugin_calls);
        let refused = unsaid.diagnostics.iter().any(Diagnostic::is_error);
        match landed.filter(|_| !refused) {
            Some(landed) => unsaid.typed(Some(landed)),
            None if refused => unsaid.refused(),
            None => {
                unsaid.diagnostics.push(Diagnostic::error(codes::UNKNOWN_POSITION, format!("'<{}{}>' names no position", walk.graph, walk.hops.trim()), walk.span));
                unsaid.refused()
            }
        }
    }

    /// The keys the run compares a record's stamp with for a type test's
    /// walk. A module stamps a record as the type it lands on, whichever
    /// selection of it the walk went through, and the run decides the last
    /// hop's WHERE on the record itself, so the last hop's selection is
    /// never part of the key: it is the member the hop's records carry where
    /// the host filed one, else the type the hop lands on.
    fn keys_a_tested_walk_s_records_carry(&self, walk: &crate::binding_types::WrittenWalk<'_>, landed: &Position, scope: ScopeId) -> Option<Vec<String>> {
        let instance = self.graph_instance(walk.graph, scope)?;
        let kept = landed_keys(&instance.schema, landed);
        let mut steps = walk.steps()?;
        let Some(last) = steps.iter().rposition(|step| matches!(step, TraversalStep::Edge(_))) else { return kept };
        let TraversalStep::Edge(hop) = &mut steps[last] else { return kept };
        let Some(filter) = hop.expression_filter.take() else { return kept };
        let Some(Position::Position(declared)) = self.walked_type_by(walk, &steps, scope).landed else { return kept };
        let Some(selected) = crate::types::pinned_member::selected_member(&instance.schema, &declared.position, &filter) else { return kept };
        match (selected.member, landed) {
            (Some(member), _) => Some(vec![member]),
            (None, Position::Union(_)) => kept,
            (None, _) => Some(vec![declared.position]),
        }
    }

    /// What the run cannot apply of each earlier hop's WHERE of a type test's
    /// walk. The run compares a record with the landing type's key alone, so
    /// a WHERE must be a selection: it picks a member (the host filed one for
    /// it) and every one of its parts picked it. Then it is a way of naming a
    /// type, and is accepted, whatever else reaches the same type by id. A
    /// WHERE that picks no member, or whose other parts also filter, is
    /// refused. The last hop's own WHERE is the record's to decide.
    fn earlier_where_the_key_does_not_carry(&self, walk: &crate::binding_types::WrittenWalk<'_>, landed: &Position, scope: ScopeId) -> Option<SharedKey> {
        let instance = self.graph_instance(walk.graph, scope)?;
        let schema = &instance.schema;
        let keys = landed_keys(schema, landed)?;
        let steps = walk.steps()?;
        let last = steps.iter().rposition(|step| matches!(step, TraversalStep::Edge(_)))?;
        let shown = |key: &str| crate::types::position::shown_name(schema, key).to_string();
        (0..last).find_map(|at| {
            let TraversalStep::Edge(edge) = &steps[at] else { return None };
            let filter = edge.expression_filter.as_deref()?;
            let mut through_the_hop = steps[..=at].to_vec();
            if let TraversalStep::Edge(unfiltered) = &mut through_the_hop[at] {
                unfiltered.expression_filter = None;
            }
            let declared = self.walked_type_by(walk, &through_the_hop, scope).landed?;
            let left_out = match &declared {
                Position::Position(declared) => match crate::types::pinned_member::selected_by(schema, &declared.position, filter) {
                    Some((selected, deciding)) if picked_by_some_parts(schema, &declared.position, filter, deciding.len()) => LeftOut::OtherParts(shown(&selected.reads_as)),
                    Some(_) => return None,
                    None => LeftOut::Unpicked(shown(&declared.position)),
                },
                other => LeftOut::Unpicked(describe_position(other)),
            };
            Some(SharedKey { edge: edge.edge_type_id.clone(), left_out, landing: keys.iter().map(|key| shown(key)).collect::<Vec<_>>().join(" | ") })
        })
    }
}

/// Whether a host's or a pin's selection of a member of `declared` was
/// decided by fewer of `filter`'s parts than it has: the others drop
/// records of the member itself.
fn picked_by_some_parts(schema: &movement_parser::catalog::types::InstanceSchema, declared: &str, filter: &Expression, deciding: usize) -> bool {
    let parts = conjuncts(filter).len();
    // A host that filed a selection and named no part of it as deciding
    // picked the member by the WHERE: by its one part, or by parts some of
    // which may only filter.
    let Ok(filter_json) = serde_json::to_value(filter) else { return true };
    let key = movement_parser::catalog::helpers::refinement_key(declared, &filter_json);
    let selection_filed = schema.refinements.as_ref().is_some_and(|table| table.contains_key(&key));
    let parts_filed = schema.selected_by.as_ref().is_some_and(|table| table.contains_key(&key));
    if selection_filed && !parts_filed {
        return parts > 1;
    }
    deciding < parts
}

/// An earlier hop's WHERE of a type test whose left out records reach the
/// type the test lands on: the hop, the member it picked, the records it
/// leaves out, and the type both reach, by the names they show.
struct SharedKey {
    edge: String,
    left_out: LeftOut,
    landing: String,
}

/// Records an earlier hop's WHERE leaves out.
enum LeftOut {
    /// The named member's, which its WHERE's other parts drop.
    OtherParts(String),
    /// The type the hop's edge lands on, picked by no WHERE.
    Unpicked(String),
}

impl SharedKey {
    fn message(&self) -> String {
        let SharedKey { edge, left_out, landing } = self;
        let how = match left_out {
            LeftOut::OtherParts(picked) => format!("picks {picked} at '{edge}' by only some parts of its WHERE"),
            LeftOut::Unpicked(_) => format!("filters '{edge}' by a WHERE that picks no member"),
        };
        let other = match left_out {
            LeftOut::OtherParts(picked) => format!("the records of {picked} its other parts leave out reach"),
            LeftOut::Unpicked(declared) => format!("every {declared} that no WHERE picks reaches"),
        };
        let remedy = match left_out {
            LeftOut::OtherParts(_) => "Write only the parts that pick it there, or test the type, and compare a field of the record beside it",
            LeftOut::Unpicked(_) => "Test the type, and compare a field of the record beside it",
        };
        format!(
            "this test's walk {how}, and {other} the same type {landing} by the rest of the walk, so the key the run compares cannot tell their records apart. {remedy} (beside a test: `d is <T> && d.Field == value`)"
        )
    }
}

/// The keys a record of `landed` is one of: its type, or a union's, which
/// `is_of` reads through; a walk's landings joined into no union of the
/// catalog's are each of its members.
fn landed_keys(schema: &movement_parser::catalog::types::InstanceSchema, landed: &Position) -> Option<Vec<String>> {
    match landed {
        Position::Position(landed) => Some(vec![landed.position.clone()]),
        Position::Union(union) if schema.unions.as_ref().is_some_and(|unions| unions.contains_key(&union.union)) => Some(vec![union.union.clone()]),
        Position::Union(union) => Some(union.variants.clone()),
        _ => None,
    }
}

/// The subject's pins extended by the test's; `None` when they contradict.
fn merge_pins(subject: &[(String, String)], test: &[(String, String)]) -> Option<Vec<(String, String)>> {
    let mut merged = subject.to_vec();
    for (key, value) in test {
        match merged.iter().find(|(k, _)| k == key) {
            Some((_, existing)) if existing != value => return None,
            Some(_) => {}
            None => merged.push((key.clone(), value.clone())),
        }
    }
    Some(merged)
}

impl crate::checker::Checker<'_> {
    fn graph_instance(&self, graph: &str, scope: ScopeId) -> Option<crate::types::position::InstanceRef> {
        match self.symbol_types(graph, scope)?.pos.as_ref()? {
            Position::Meta { instance } => Some(instance.clone()),
            _ => None,
        }
    }

    fn union_of(&self, name: &str, scope: ScopeId) -> Option<crate::types::position::UnionPosition> {
        match self.symbol_types(name, scope)?.pos.as_ref()? {
            Position::Union(u) => Some(u.clone()),
            _ => None,
        }
    }

    /// The records `name` may be one of (`Memo | Remark`): its position, or
    /// the record its value holds.
    fn one_of(&self, name: &str, scope: ScopeId) -> Option<OneOf> {
        let types = self.symbol_types(name, scope)?;
        let typed = types.pos.clone().or_else(|| match types.field.as_ref().map(crate::types::field::strip_absent) {
            Some(Ty::Record(Some(position))) => Some((**position).clone()),
            _ => None,
        })?;
        let (of, may_be_empty) = match typed {
            Position::MaybeEmpty(of) => (*of, true),
            other => (other, crate::types::field::is_maybe_absent(types.field.as_ref())),
        };
        let Position::OneOf(members) = of else { return None };
        Some(OneOf { members, may_be_empty })
    }

    /// Re-declares `name` (resolved from `scope`) into `into` as `position`,
    /// its value's record with it.
    fn declare_one_of(&mut self, name: &str, scope: ScopeId, into: ScopeId, position: Position) {
        let Resolution::Found(id) = self.scopes.resolve(scope, name) else { return };
        let mut symbol = self.scopes.symbol(id).clone();
        if symbol.types.field.is_some() {
            symbol.types.field = Some(Ty::record(Some(position.clone())));
        }
        symbol.types.pos = Some(position);
        let narrowed = self.scopes.add_symbol(symbol);
        self.scopes.declare(into, narrowed);
    }

    /// Re-declares `name` (resolved from `scope`) into `into` with a sharper position.
    fn declare_narrowed(&mut self, name: &str, scope: ScopeId, into: ScopeId, position: Option<Position>) {
        let Resolution::Found(id) = self.scopes.resolve(scope, name) else { return };
        let mut symbol = self.scopes.symbol(id).clone();
        symbol.types.pos = position;
        let narrowed = self.scopes.add_symbol(symbol);
        self.scopes.declare(into, narrowed);
    }

    /// What is an `IS` test's own: the keys it stamps for the run and the
    /// narrowing a positive test declares into the arm (`narrow_into`). Its
    /// type's refusals are the one method's, as the type of a test. `type_`
    /// is as written (`is_type_written_in_place`).
    pub fn check_is_test(
        &mut self,
        subject_raw: &str,
        type_: &movement_parser::lowering::condition::IsType,
        span: movement_parser::ast::Span,
        scope: ScopeId,
        narrow_into: Option<ScopeId>,
    ) {
        let subject = subject_raw.trim();
        let bare = crate::slots::is_bare_ident(subject);
        let written = movement_parser::ast::TypeRef {
            graph: type_.graph.clone(),
            position: type_.position.clone(),
            hops_raw: type_.hops_raw.clone(),
            field: None,
            nullable: None,
            span,
        };
        let found = self.report_written_type(&movement_parser::ast::ParamTypeRef::Name(written), scope, &WalkUse::Test { subject });
        let Some(graph_id) = found.graph else { return };
        if found.refused {
            return;
        }
        if self.scopes.symbol(graph_id).kind == crate::scope::SymbolKind::Shape {
            // A structural test of the declared node the type names (the
            // declaration's root, or a node nested in it, which its walk
            // lands on): the arm keeps every member that conforms (or that
            // nothing could compare).
            let declared = match (&type_.position, &type_.hops_raw, found.landed) {
                (None, None, _) => self.declared_root_record(graph_id),
                (_, _, Some(Position::Position(nested))) => Some(nested),
                _ => None,
            };
            if let Some(into) = narrow_into
                && let Some(declared) = declared
                && let Some(union) = self.union_of(subject, scope)
            {
                let conforming: Vec<String> =
                    union.variants.iter().filter(|v| self.conforms_to_declared_node(&union.instance, v, &declared) != Some(false)).cloned().collect();
                if conforming.len() != union.variants.len() {
                    self.declare_narrowed(subject, scope, into, Some(residual_union(&union, &conforming)));
                }
            }
            return;
        }
        let instance = self.graph_instance(&type_.graph, scope);
        let keyed = if let (Some(instance), Some(hops)) = (&instance, &type_.hops_raw)
            && crate::types::event_address::is_longer_walk(hops)
        {
            // A true test of a walk is a true test of the record type it
            // lands on, by its key. A walk landing on one of several types
            // narrows nothing: what only some offer stays refused.
            let walk = crate::binding_types::WrittenWalk { graph: &type_.graph, hops, span };
            let landed = found.landed;
            let carried = landed.as_ref().and_then(|landed| self.keys_a_tested_walk_s_records_carry(&walk, landed, scope));
            if let Some(keys) = carried {
                self.stamp_is_keys(span, type_, keys);
            }
            match landed {
                Some(Position::Position(landed)) => {
                    movement_parser::lowering::condition::IsType { graph: type_.graph.clone(), position: Some(landed.position.clone()), hops_raw: None }
                }
                Some(Position::Union(union)) => {
                    let as_union = movement_parser::lowering::condition::IsType { graph: type_.graph.clone(), position: Some(union.union), hops_raw: None };
                    return self.warn_union_matches(instance, &as_union, span);
                }
                _ => return,
            }
        } else {
            let Some(keyed) = self.is_type_by_key(type_.clone(), scope) else { return };
            let key = match (&instance, &keyed.hops_raw) {
                (Some(instance), Some(hops)) => landed_as_type(instance, &keyed.graph, hops).and_then(|landed| landed.position),
                _ => keyed.position.clone(),
            };
            if let Some(key) = key {
                self.stamp_is_keys(span, type_, vec![key]);
            }
            keyed
        };
        let type_ = &keyed;
        if let Some(instance) = &instance {
            self.warn_union_matches(instance, type_, span);
        }
        if let (true, Some(instance), Some(position), None) = (bare, &instance, &type_.position, &type_.hops_raw)
            && let Some(value) = self.never_is(subject, scope, instance, position)
        {
            let tested = describe_position(&Position::record(instance.clone(), position.clone()));
            let mut warning = crate::Diagnostic::error(
                codes::IS_NO_OVERLAP,
                format!("'{subject}' is {value}, never {tested}: the types have no overlap, so this test is always false. Test for one of what it may be"),
                span,
            );
            warning.severity = Some(Severity::Warning);
            self.push(warning);
        }
        let (Some(into), Some(instance), true) = (narrow_into, instance, bare) else { return };
        // A true test with a hop is a true test of the type the hop lands on
        // and of each `x.F == "text"` its WHERE states, as `is <…[:T]->> &&
        // v.F == "text"` narrows.
        let Some(as_type) = (match &type_.hops_raw {
            Some(hops) => landed_as_type(&instance, &type_.graph, hops),
            None => Some(type_.clone()),
        }) else {
            return;
        };
        let narrowed = self.narrow_is_true(subject, &as_type, scope, into);
        for (field, text) in type_.hops_raw.as_deref().map(where_pins).unwrap_or_default() {
            self.narrow_by_choice(subject, &field, &text, true, into);
        }
        if narrowed {
            return;
        }
        let subject_pos = self.symbol_types(subject, scope).and_then(|t| t.pos.clone());
        // The same type guard on a value that may be a record or may be
        // something else (`v = COALESCE(org, "x")`): inside the arm it IS the
        // record the test names — TypeScript's `Org | string` narrowed.
        if let (None, Some(position), None) = (&subject_pos, &as_type.position, &as_type.hops_raw)
            && let Resolution::Found(id) = self.scopes.resolve(scope, subject)
            && {
                let types = &self.scopes.symbol(id).types;
                crate::types::field::mixes_record_with_value(types.field.as_ref()) || crate::types::field::mixes_record_with_value(types.may_hold.as_ref())
            }
        {
            let narrowed = Position::record(instance.clone(), position.clone());
            let mut symbol = self.scopes.symbol(id).clone();
            symbol.types.may_hold = None;
            symbol.types.field = Some(Ty::record(Some(narrowed.clone())));
            symbol.types.pos = Some(narrowed);
            let narrowed = self.scopes.add_symbol(symbol);
            self.scopes.declare(into, narrowed);
        }
        let Some(hops) = &type_.hops_raw else { return };
        let Some(test) = crate::types::event_address::event_address_in(&instance, hops) else { return };
        let (subject_instance, subject_address) = match &subject_pos {
            Some(Position::Position(p)) => (&p.instance, crate::types::event_address::EventAddress { event: p.position.clone(), narrowing: Vec::new() }),
            Some(Position::Union(u)) => {
                (&u.instance, u.address.clone().unwrap_or(crate::types::event_address::EventAddress { event: u.union.clone(), narrowing: Vec::new() }))
            }
            _ => return,
        };
        if !crate::types::position::same_instance(subject_instance, &instance) || subject_address.event != test.event {
            return;
        }
        let Some(merged) = merge_pins(&subject_address.narrowing, &test.narrowing) else { return };
        let address = crate::types::event_address::EventAddress { event: test.event, narrowing: merged };
        let narrowed = !address.narrowing.is_empty();
        let resolved = match crate::types::position::position_ref_in(&instance, &crate::types::event_address::event_address_key(&address)) {
            Some(Position::Position(mut p)) => {
                if narrowed {
                    p.narrows = Some(address.event.clone());
                }
                Position::Position(p)
            }
            Some(Position::Union(mut u)) => {
                if narrowed {
                    u.narrows = Some(address.event.clone());
                }
                u.address = Some(address);
                Position::Union(u)
            }
            _ => return,
        };
        self.declare_narrowed(subject, scope, into, Some(resolved));
    }

    /// What a true `subject IS <g-[:T]->>` makes a value that is one of
    /// several records (`Memo | Remark`: the member(s) it names) or a
    /// union's record (the variant), declared into `into`, as TypeScript
    /// narrows a union. False where the subject is neither.
    pub fn narrow_is_true(&mut self, subject: &str, type_: &movement_parser::lowering::condition::IsType, scope: ScopeId, into: ScopeId) -> bool {
        let (Some(position), None) = (&type_.position, &type_.hops_raw) else { return false };
        let Some(instance) = self.graph_instance(&type_.graph, scope) else { return false };
        if let Some(one_of) = self.one_of(subject, scope) {
            let named = one_of.named(&instance, position);
            if let Some(narrowed) = crate::types::unions::join_positions(&named.iter().collect::<Vec<_>>()) {
                self.declare_one_of(subject, scope, into, narrowed.position);
            }
            return true;
        }
        if let Some(union) = self.union_of(subject, scope)
            && crate::types::position::same_instance(&union.instance, &instance)
            && union.variants.contains(position)
        {
            self.declare_narrowed(subject, scope, into, Some(Position::record(instance, position.clone())));
        }
        false
    }

    /// What `name.field == "text"` (`equal`) or `!=` makes of `name` where it
    /// holds, declared into `into` as a true `is` declares: the members whose
    /// field admits it (`narrowed_by_choice`), as TypeScript narrows a
    /// discriminated union by `x.kind === "a"`.
    pub fn narrow_by_choice(&mut self, name: &str, field: &str, text: &str, equal: bool, into: ScopeId) {
        let position = match self.one_of(name, into) {
            Some(OneOf { members, may_be_empty: true }) => Position::MaybeEmpty(Box::new(Position::OneOf(members))),
            Some(OneOf { members, may_be_empty: false }) => Position::OneOf(members),
            None => match self.union_of(name, into) {
                Some(union) => Position::Union(union),
                None => return,
            },
        };
        if let Some(narrowed) = crate::types::pinned_member::narrowed_by_choice(&position, field, text, equal) {
            self.declare_one_of(name, into, into, narrowed);
        }
    }

    /// What `subject` may be, described, where none of it can be a record of
    /// `position` in `instance`: one of several records none of which is
    /// one (or narrows one), or a union none of whose variants is.
    fn never_is(&self, subject: &str, scope: ScopeId, instance: &crate::types::position::InstanceRef, position: &str) -> Option<String> {
        if !matches!(crate::types::position::position_ref_in(instance, position), Some(Position::Position(_))) {
            return None;
        }
        if let Some(one_of) = self.one_of(subject, scope) {
            let same = one_of.members.iter().any(|member| matches!(member, Position::Position(r) if crate::types::position::same_instance(&r.instance, instance)));
            return (same && one_of.named(instance, position).is_empty()).then(|| describe_position(&Position::OneOf(one_of.members.clone())));
        }
        let union = self.union_of(subject, scope)?;
        if !crate::types::position::same_instance(&union.instance, instance) {
            return None;
        }
        let overlaps = union.variants.iter().any(|variant| {
            variant == position
                || match crate::types::position::position_ref_in(instance, variant) {
                    Some(Position::Position(record)) => record.position == position || record.narrows.as_deref() == Some(position),
                    _ => true,
                }
        });
        (!overlaps).then(|| describe_position(&Position::Union(union)))
    }

    /// `collectIsElimination`: a bare `IS` that failed rules its variant out.
    pub fn collect_is_elimination(&self, condition: &movement_parser::lowering::condition::MovementCondition, scope: ScopeId, ruled_out: &mut RuledOut) {
        let movement_parser::lowering::condition::MovementCondition::IsTest { subject_raw, type_ } = condition else { return };
        let Ok(Some(type_)) = &self.is_type_in_place(type_, scope) else { return };
        let subject = subject_raw.trim();
        if !crate::slots::is_bare_ident(subject) {
            return;
        }
        if let (Some(position), None) = (&type_.position, &type_.hops_raw)
            && self.one_of(subject, scope).is_some()
            && let Some(instance) = self.graph_instance(&type_.graph, scope)
        {
            let eliminated = ruled_out.entry(subject.to_string()).or_default();
            let test = one_of_test(&instance, position);
            if !eliminated.contains(&test) {
                eliminated.push(test);
            }
            return;
        }
        let Resolution::Found(graph) = self.scopes.resolve(scope, &type_.graph) else { return };
        let Some(union) = self.union_of(subject, scope) else { return };
        if self.scopes.symbol(graph).kind == crate::scope::SymbolKind::Shape {
            if type_.position.is_some() || type_.hops_raw.is_some() {
                return;
            }
            let Some(declared) = self.declared_root_record(graph) else { return };
            // Only a member proved to conform is ruled out by the failure.
            let conforming: Vec<String> =
                union.variants.iter().filter(|v| self.conforms_to_declared_node(&union.instance, v, &declared) == Some(true)).cloned().collect();
            let eliminated = ruled_out.entry(subject.to_string()).or_default();
            for variant in conforming {
                if !eliminated.contains(&variant) {
                    eliminated.push(variant);
                }
            }
            return;
        }
        let Some(instance) = self.graph_instance(&type_.graph, scope) else { return };
        if !crate::types::position::same_instance(&union.instance, &instance) {
            return;
        }
        let Some(variant) = ruled_out_variant(type_, &union) else { return };
        let eliminated = ruled_out.entry(subject.to_string()).or_default();
        if !eliminated.contains(&variant) {
            eliminated.push(variant);
        }
    }

    /// `declareEliminated`: each subject, its union minus what was ruled out.
    pub fn declare_eliminated(&mut self, ruled_out: &RuledOut, scope: ScopeId, into: ScopeId) {
        for (name, eliminated) in ruled_out {
            if let Some(one_of) = self.one_of(name, scope) {
                let mut rest = one_of.members.clone();
                for test in eliminated {
                    let Some((instance, position)) = test.split_once('\u{0}') else { continue };
                    rest.retain(|member| !is_member_named(member, instance, position));
                }
                if rest.len() < one_of.members.len()
                    && let Some(joined) = crate::types::unions::join_positions(&rest.iter().collect::<Vec<_>>())
                {
                    let position = if one_of.may_be_empty { Position::MaybeEmpty(Box::new(joined.position)) } else { joined.position };
                    self.declare_one_of(name, scope, into, position);
                }
                continue;
            }
            let Some(union) = self.union_of(name, scope) else { continue };
            let remaining: Vec<String> = union.variants.iter().filter(|v| !eliminated.contains(v)).cloned().collect();
            if remaining.len() == union.variants.len() {
                continue;
            }
            self.declare_narrowed(name, scope, into, Some(residual_union(&union, &remaining)));
        }
    }
}

impl crate::checker::Checker<'_> {
    /// `checkWalkKeepsWhatIsWritten`, the hop half: what the lowering would
    /// drop from a walk written in an expression. A walk ending in a resource
    /// hop is the extraction family's.
    pub fn check_walk_keeps_what_is_written(&mut self, hops: &[movement_parser::tree::Hop], span: movement_parser::ast::Span) {
        for hop in hops {
            let label = hop.label.text.as_str();
            if label == "#transform" {
                let message = self.transform_hop_retired_message(hop);
                self.report(codes::TRANSFORM_HOP_RETIRED, message, span);
                continue;
            }
            // `endingHop`: the label up to its first ':' or space.
            let base = label.split(|c: char| c == ':' || c.is_whitespace()).next().unwrap_or(label);
            if base == "#linked" {
                self.report(codes::LINKED_HOP_RETIRED, crate::families::writes::linked_hop_retired_message(), span);
                continue;
            }
            // `isRetiredMetaHop`: its own diagnostic, never the settings one.
            if label.starts_with('#') && label != "#extract" {
                self.report(codes::META_HOP_RETIRED, meta_hop_retired_message(label), span);
                continue;
            }
            if hop.config.is_some() {
                self.report(
                    codes::HOP_CONFIG_UNREAD,
                    format!("the settings '{{ … }}' on the hop '{label}' are not read — a hop takes no settings. Remove them, or say what they mean in the hop's WHERE"),
                    span,
                );
            }
        }
    }

    /// `reportMetaHopsInTypeRef`: a type's address walks no `#` hop either,
    /// refused where the address is written.
    pub fn meta_hops_in_type_ref(hops_raw: &str, span: movement_parser::ast::Span) -> Vec<Diagnostic> {
        // `hopsOfAddress`: the address read by the expression grammar; none
        // when it does not parse (the address's own check says so).
        let parsed = movement_parser::expr::parse_expression(&format!("__address_probe__{hops_raw}"));
        let Ok(movement_parser::tree::MExpr::Path { hops, .. }) = &parsed else { return Vec::new() };
        hops.iter()
            .filter(|hop| hop.label.text.starts_with('#') && hop.label.text != "#extract")
            .map(|hop| Diagnostic::error(codes::META_HOP_RETIRED, meta_hop_retired_message(&hop.label.text), span))
            .collect()
    }

    /// `transformHopRetiredMessage`: the call to write instead, named from
    /// the hop's `plugin` setting when the catalog knows it.
    fn transform_hop_retired_message(&self, hop: &movement_parser::tree::Hop) -> String {
        use crate::families::names::import_line;
        use movement_parser::tree::{MExpr, MapKey, MapMember, StringPart};
        let lead = "the '#transform' hop is retired — the movement engine never runs it. Import the plugin and call it with the value it reads";
        let plugin = hop.config.as_ref().and_then(|config| {
            config.entries.iter().find_map(|entry| match entry {
                MapMember::Entry { key, value } if map_key_text(key) == "plugin" => Some(value),
                _ => None,
            })
        });
        let plugin = match plugin {
            Some(MExpr::String { parts, .. }) => match parts.as_slice() {
                [StringPart::Text(text)] => Some(text.as_str()),
                _ => None,
            },
            _ => None,
        };
        fn map_key_text(key: &MapKey) -> &str {
            match key {
                MapKey::Name(name) => &name.text,
                MapKey::String(key) => &key.text,
            }
        }
        let Some((plugin, spec)) = plugin.and_then(|p| self.catalog.plugin(p).map(|spec| (p, spec))) else {
            return format!("{lead}, e.g. '{}', then 'page = fetch_url(m.u)'", import_line("fetch_url", "plugins"));
        };
        transform_hop_as_function(plugin, spec)
    }
}

/// `transformHopAsFunction`: a plugin is a function,
/// a stage-only one too (the extraction stage went with the keyword).
fn transform_hop_as_function(plugin: &str, spec: &movement_parser::catalog::types::PluginSpec) -> String {
    use crate::families::names::{import_line, spell_name};
    let lead = "the '#transform' hop is retired — there are no meta edges, and a plugin is a function";
    let name = spell_name(plugin);
    // Its arguments by position, each written as the parameter it is.
    let args = spec.signature().params.iter().map(|param| param.name.as_str()).collect::<Vec<_>>().join(", ");
    format!(
        "{lead}: import it and call it, and bind what it hands back like any function's result — '{}', then 'out = {name}({})'",
        import_line(plugin, "plugins"),
        if args.is_empty() { "…" } else { &args }
    )
}

/// `metaHopRetiredMessage`.
fn meta_hop_retired_message(label: &str) -> String {
    let lead = format!("'-[:{label}]->' is a '#' hop, and '#' hops are retired — there are no meta edges, only the edges a system declares");
    if label == "#transform" {
        return format!("{lead}. A plugin is a function: import it and call it ('import {{ fetch_url }} from plugins', then 'page = fetch_url(…)')");
    }
    if label == "#linked" || label.starts_with("#linked ") {
        return format!("{lead}. Keep the write's handle and read from it ('rec = write crm-[:Companies]-> {{ … }}', then 'rec.<field>')");
    }
    if label.split(|c: char| c == ':' || c.is_whitespace()).next() == Some("#resources") {
        return format!("{lead}. '#resources' is the old spelling of the resource edge: write '-[f:_resources]->' off an extraction's result, or walk the edge a system declares to a record's files");
    }
    format!("{lead}. Walk an edge the record has; for what a plugin computes, import the plugin and call it ('import {{ fetch_url }} from plugins', then 'page = fetch_url(…)')")
}

impl crate::checker::Checker<'_> {
    /// A movement parameter typed against an event on an instance the
    /// catalog has no description of (`checkMovement`): nothing types it, so
    /// what is read or written off it is said where it is.
    pub(crate) fn note_undescribed_event(&mut self, body: ScopeId, param: &str, type_: &movement_parser::ast::ParamTypeRef, graph: Option<crate::scope::SymbolId>) {
        // A union's members are each noted where its graph resolves
        // (`note_closure_undescribed_event`'s path), never through one graph.
        let movement_parser::ast::ParamTypeRef::Name(reference) = type_ else { return };
        let (Some(hops), Some(graph)) = (&reference.hops_raw, graph) else { return };
        let symbol = self.scopes.symbol(graph);
        if symbol.kind != crate::scope::SymbolKind::Instance || symbol.instance.as_ref().is_some_and(|i| i.schema.is_some()) {
            return;
        }
        // An adapter the catalog doesn't know is its own error already.
        if !symbol.adapter.as_deref().is_some_and(|adapter| self.catalog.adapter(adapter).is_some()) {
            return;
        }
        let Some(address) = crate::types::event_address::event_address_of_hops(hops) else { return };
        let event = UndescribedEvent { instance: reference.graph.clone(), event: address.event };
        if let Some(id) = self.scopes.scope(body).symbols.get(param).copied() {
            let symbol = self.scopes.symbol_mut(id);
            symbol.undescribed_event = Some(event);
            // It is still a record, only not which one: a value it reaches is
            // refused as a record is (check.ts `undescribedEventPlane`).
            symbol.types.is_record = true;
        }
    }

    /// `closureParamUndescribedEvent`: `note_undescribed_event` for a
    /// closure's parameter, whose type `type_param` has already resolved (and
    /// reported on).
    pub(crate) fn note_closure_undescribed_event(&mut self, body: ScopeId, param: &str, type_: &movement_parser::ast::ParamTypeRef, scope: ScopeId) {
        use movement_parser::ast::ParamTypeRef;
        let reference = match type_ {
            ParamTypeRef::Name(reference) => reference,
            ParamTypeRef::Union(union) => {
                for member in &union.members {
                    self.note_closure_undescribed_event(body, param, &ParamTypeRef::Name(member.clone()), scope);
                }
                return;
            }
            ParamTypeRef::Value(_) => return,
        };
        let crate::scope::Resolution::Found(graph) = self.scopes.resolve(scope, &reference.graph) else { return };
        if let Some(id) = self.scopes.scope(body).symbols.get(param).copied() {
            let types = &self.scopes.symbol(id).types;
            if types.pos.is_some() || types.field.is_some() {
                return;
            }
        }
        self.note_undescribed_event(body, param, type_, Some(graph));
    }

    /// `x = go`, `go` an undescribed event: the second name
    /// keeps what reads off it are refused for, as the first does (check.ts,
    /// the alias branch of `checkRValue`).
    pub(crate) fn note_undescribed_alias(&mut self, name: &str, value: &movement_parser::ast::RValue, scope: ScopeId) {
        let movement_parser::ast::RValue::Expr { expr } = value else { return };
        let raw = expr.raw.trim();
        if !crate::slots::is_bare_ident(raw) {
            return;
        }
        let crate::scope::Resolution::Found(aliased) = self.scopes.resolve(scope, raw) else { return };
        let aliased = self.scopes.symbol(aliased);
        if aliased.types.pos.is_some() {
            return;
        }
        let Some(event) = aliased.undescribed_event.clone() else { return };
        if let Some(id) = self.scopes.scope(scope).symbols.get(name).copied() {
            self.scopes.symbol_mut(id).undescribed_event = Some(event);
        }
    }

    /// `reportUndescribedEvent` (check.ts): a walk or a write off `name`.
    pub(crate) fn report_undescribed_event_head(&mut self, id: crate::scope::SymbolId, name: &str, span: movement_parser::ast::Span) {
        let symbol = self.scopes.symbol(id);
        if symbol.types.pos.is_some() {
            return;
        }
        let Some(event) = symbol.undescribed_event.clone() else { return };
        self.push(undescribed_event_diagnostic(name, &event, span));
    }
}

// ── A walk off a json value ──

impl crate::checker::Checker<'_> {
    /// A walk off a name that holds a json value: a json map has no
    /// relationships, so the walk reaches nothing.
    pub fn report_walk_off_json(&mut self, name: &str, hops: &str, span: movement_parser::ast::Span, scope: crate::scope::ScopeId) {
        let crate::scope::Resolution::Found(id) = self.scopes.resolve(scope, name) else { return };
        let types = &self.scopes.symbol(id).types;
        if types.pos.is_some() || !matches!(types.field.as_ref().map(crate::types::field::strip_absent), Some(crate::types::field::Ty::Json)) {
            return;
        }
        let shown = crate::families::names::spell_name(name);
        self.report(
            crate::codes::JSON_HAS_NO_EDGES,
            format!("'{shown}' holds a json value, and a json value has no relationships — '{}' walks nothing. Read a key with a dot ('{shown}.key'), or walk the record the value came from", hops.trim()),
            span,
        );
    }
}

// ── A walk with no root ──

/// A head with no root: the engine walks from a record a name holds, and
/// none says which.
pub fn rootless_head_message(hops_raw: &str) -> String {
    let hops = hops_raw.trim();
    format!("'{hops}' has no root, so nothing says which record it walks from — name the record it starts at: 'x{hops}'")
}

/// A walk in an expression with no root, outside the one place it has a
/// record to start from: `EXISTS(-[…]->)` inside a hop's WHERE or ORDER BY
/// reads the record that hop lands on.
pub fn rootless_walk_message(first_hop: &str) -> String {
    format!(
        "'-[:{first_hop}]->' has no root, so nothing says which record it walks from — name the record it starts at ('x-[:{first_hop}]->'). Only inside a hop's WHERE does 'EXISTS(-[:{first_hop}]->)' walk from a record: the one that hop lands on"
    )
}
