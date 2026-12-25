//! `listen to x { settings }` is retired in 0.13: a listen is a traversal
//! ending on the edge its events arrive on. Each settings listen is told so,
//! with the traversal it becomes when its module declares how its settings
//! map (`listenSettingsBecome`) and every key it writes maps from a literal.
//!
//! Code: MOV_LISTEN_SETTINGS_RETIRED. An error carrying its rewrite: no
//! release from 0.13 serves a settings listen, and on a move up from 0.12 the
//! pin holds until each is rewritten.

use movement_parser::ast::{ListenDeclaration, ParamTypeRef, Span};
use movement_parser::catalog::types::{ArgKind, Composite, FieldChange, FieldType, InstanceSchema, KeyBecomes, KeyOp, PositionRef, SettingsBecome, SettingsValue, SpelledValue};
use movement_parser::lowering::expression::{Expression, FilterOperator, ListElement, LogicalOp, StaticValue, TraversalStep};
use serde_json::json;

use crate::checker::Checker;
use crate::codes;
use crate::diagnostic::Diagnostic;
use crate::families::filter_split::{EdgeView, spell_on, split_where};
use crate::families::names::spell_name;
use crate::families::values::owned_value_error;
use crate::types::field::{OwnedScalar, Ty, is_list_never_absent, spell_type, strip_absent};
use crate::scope::{Resolution, ScopeId, SymbolKind};
use crate::slots::expression_of_slot;

use super::{EVERY_KEY, POLL_INTERVAL_KEY, SUPPRESS_SELF_KEY};

/// The settings key naming the events a listen heard; leaving it out meant
/// what its mapping says (`absent`).
const EVENTS_KEY: &str = "events";

const SUPPRESS_SELF_NOTE: &str = " (`suppress_self` is gone: a two-way sync's own echo now runs once more and finds nothing to change)";
const EVERY_NOTE: &str = " (`every` is gone: the module sets the interval; set `pollEvery` for this connection in lf.yaml)";

/// A compared field whose values a listen compares by identity, not by
/// value (`fieldChange` on a list of files).
fn uncompared_note(field: &str, holds: &str) -> String {
    format!(
        " (`{field}` holds {holds}, which a listen compares by identity rather than by value, so this listen may run on every update of a row where 0.12 ran when `{field}` changed: check it before applying)"
    )
}

fn host_judged_note(fields: &[String]) -> String {
    format!(" (the module can't take several values of {} together, so this listen compares each exactly as the field holds it, where 0.12 handed them all to the module: check they still match)", quoted(fields))
}

/// The traversal a settings listen becomes, spelled.
struct Rewrite {
    /// `gh-[n:Notifications WHERE …]->`.
    path: String,
    /// What a parameter typed as the 0.12 event position is typed as now.
    param_type: String,
    /// The 0.12 event position the mapping it came from retypes.
    param_from: Option<String>,
    /// The fields a key's several values compare by an OR the module does
    /// not take together, so the host compares each value exactly where
    /// 0.12 handed them all to the module.
    host_judged: Vec<String>,
    /// The note for a compared field a listen compares by identity.
    uncompared: Option<String>,
    /// What the module says its traversal hears otherwise than the
    /// settings listen did (`changed`), once each.
    changed: Vec<String>,
}

impl Checker<'_> {
    /// MOV_LISTEN_SETTINGS_RETIRED for a settings listen at file level.
    pub(super) fn report_settings_retired(&mut self, statement: &ListenDeclaration, scope: ScopeId) {
        let instance = match self.scopes.resolve(scope, &statement.instance) {
            Resolution::Found(id) => Some(self.scopes.symbol(id)).filter(|s| s.kind == SymbolKind::Instance && statement.construct.is_none()),
            _ => None,
        };
        let spec = instance.and_then(|s| s.adapter.as_deref()).and_then(|a| self.catalog.adapter(a));
        let built = instance.and_then(|s| s.instance.clone());
        let become_ = spec.and_then(|s| s.listen_settings_become.as_ref());

        let config = |key: &str| statement.config.iter().find(|a| a.name == key);
        let suppresses_self = config(SUPPRESS_SELF_KEY).is_some_and(|a| a.is_type != Some(true) && a.value.raw.trim() == "true");
        let every = config(EVERY_KEY).or_else(|| config(POLL_INTERVAL_KEY)).is_some();
        let mut notes = String::new();
        if suppresses_self {
            notes.push_str(SUPPRESS_SELF_NOTE);
        }
        if every {
            notes.push_str(EVERY_NOTE);
        }

        let positioned = |key: &str| {
            spec.is_some_and(|s| s.construction_args.iter().any(|a| a.kind == ArgKind::Position && a.name == key))
                && built.as_ref().is_some_and(|i| i.construction_args.contains_key(key))
        };
        let schema = built.as_ref().and_then(|i| i.schema.as_ref());
        let zones = self.zones;
        let refusal = |owned: &OwnedScalar, literal: &str| owned_value_error(literal, owned, &|zone| Some(zones.is_zone(zone)));
        let rewrite = become_.zip(schema).map(|(become_, schema)| {
            let from = Narrowing { schema, positioned: &positioned, refusal: &refusal };
            rewrite_of(statement, become_, &from)
        });
        let instance_name = spell_name(&statement.instance);
        let movement = spell_name(&statement.movement);
        let path = match (&rewrite, become_) {
            (Some(Ok(rewrite)), _) => rewrite.path.clone(),
            (_, Some(become_)) => bare_path(&instance_name, become_, &positioned, schema),
            (_, None) => format!("{instance_name}-[:…]->"),
        };
        let why_no_fix = match &rewrite {
            Some(Err(NoRewrite::Unbounded)) => " (its settings name no value that bounds the edge, so there is no rewrite: name the one it listens for)".to_string(),
            Some(Err(NoRewrite::Refused(reason) | NoRewrite::Unnarrowed { reason, .. })) => format!(" (there is no rewrite: {reason})"),
            Some(Err(NoRewrite::SeveralEdges(edges))) => format!(" (there is no rewrite: its events arrive on {}, so write one listen for each)", quoted(edges)),
            Some(Err(NoRewrite::UnmappedEvents { unnamed, events })) => {
                format!(" (there is no rewrite: {instance_name} has no event {}; its events are {})", quoted(unnamed), quoted(events))
            }
            _ => String::new(),
        };
        let walks = match &rewrite {
            Some(Err(NoRewrite::Unnarrowed { path, .. })) => Some(path.clone()),
            _ => None,
        };
        let rewrite = rewrite.and_then(Result::ok);
        let host_judged = rewrite.as_ref().map_or(&[][..], |r| r.host_judged.as_slice());
        if !host_judged.is_empty() {
            notes.push_str(&host_judged_note(host_judged));
        }
        if let Some(note) = rewrite.as_ref().and_then(|r| r.uncompared.as_deref()) {
            notes.push_str(note);
        }
        for note in rewrite.as_ref().map_or(&[][..], |r| r.changed.as_slice()) {
            notes.push_str(&format!(" ({note})"));
        }
        let message = format!(
            "`listen to {instance_name} {{ … }}` is retired in 0.13: a listen is a traversal ending on the edge its events arrive on. Write `listen to {path} fire {movement}`{notes}{why_no_fix}"
        );
        let mut diagnostic = Diagnostic { walks, ..Diagnostic::error(codes::LISTEN_SETTINGS_RETIRED, message, statement.span) };
        if let Some(rewrite) = rewrite {
            let alias = statement.alias.as_ref().map(|a| format!(" as {}", serde_json::to_string(a).unwrap_or_default())).unwrap_or_default();
            let mut edits = vec![json!({ "span": statement.span, "text": format!("listen{alias} to {path} fire {movement}") })];
            if let Some(span) = rewrite.param_from.as_deref().and_then(|from| self.param_from_span(statement, from, scope)) {
                edits.push(json!({ "span": span, "text": rewrite.param_type }));
            }
            let safe = !suppresses_self && !every && rewrite.host_judged.is_empty() && rewrite.uncompared.is_none() && rewrite.changed.is_empty();
            diagnostic.fix = Some(if safe { json!({ "edits": edits, "safe": true }) } else { json!({ "edits": edits }) });
        }
        self.push(diagnostic);
    }

    /// Where the fired function's parameter type is written, when it names
    /// the 0.12 event position the module's settings listens fired with.
    fn param_from_span(&self, statement: &ListenDeclaration, from: &str, scope: ScopeId) -> Option<Span> {
        let id = self.scopes.resolve_function(scope, &statement.movement)?;
        let symbol = self.scopes.symbol(id);
        if symbol.kind != SymbolKind::Movement || symbol.imported_name.is_some() {
            return None;
        }
        let info = self.listens.movement_info(id)?;
        let [param] = info.params.as_slice() else { return None };
        let Some(ParamTypeRef::Name(declared)) = &param.type_ else { return None };
        // Named bare (`<crm-[:Organization]->>`), or as the one edge of an
        // address its WHERE narrows (Airtable's
        // ``<hiring-[:`Record Change` WHERE `table` == "tbl…"]->>``).
        let addressed = || declared.hops_raw.as_deref().and_then(crate::types::event_address::event_address_of_hops).map(|address| address.event);
        let names = declared.position.as_deref() == Some(from) || addressed().as_deref() == Some(from);
        (declared.graph == statement.instance && names).then_some(declared.span)
    }
}

/// Names in backticks, joined by "and".
fn quoted(names: &[String]) -> String {
    names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(" and ")
}

/// What a rewrite reads besides the listen and its module's mapping.
struct Narrowing<'a> {
    schema: &'a InstanceSchema,
    /// Whether the connection's construction is positioned by a key.
    positioned: &'a dyn Fn(&str) -> bool,
    /// Why an owned field's type refuses a literal, as the checker says it.
    refusal: &'a dyn Fn(&OwnedScalar, &str) -> Option<String>,
}

/// Why a settings listen has no rewrite.
enum NoRewrite {
    /// A key has no mapping, a value is not a literal or has no spelling, a
    /// hop has no alias, or the path is all taken by the connection's
    /// position.
    Unmapped,
    /// A kept hop would range over an unbounded edge.
    Unbounded,
    /// A value written as its field holds it is one the field's owned type
    /// refuses: the checker's reason.
    Refused(String),
    /// Its `events` name events of more than one mapping (`byEvent`): the
    /// edges they arrive on.
    SeveralEdges(Vec<String>),
    /// Its `events` name events the mapping (`byEvent`) does not, beside ones
    /// it does: those, and the events it names.
    UnmappedEvents { unnamed: Vec<String>, events: Vec<String> },
    /// The compared field is not one of every table's rows, and the catalog
    /// was not narrowed by the rewrite's hops, so the field could not be
    /// checked against its table's: why, and the traversal to narrow by.
    Unnarrowed { reason: String, path: String },
}

/// The mapping a listen takes: the one its `events` choose (`byEvent`),
/// with `events` spent choosing it unless that mapping compares them too
/// (Stripe's `invoice.paid` chooses an invoice's `Changes` and is its
/// `Kind`), else the module's own. A listen that leaves `events` out chooses
/// by what the module's own `events` key says leaving them out heard
/// (Stripe's: every event, on every edge). Its events heard on more than one
/// edge (a mapping's `alsoArrivesOn`) have no rewrite. With it, what each
/// mapping its events chose says the traversal hears otherwise (`changed`).
fn chosen<'b>(statement: &ListenDeclaration, become_: &'b SettingsBecome) -> Result<Chosen<'b>, NoRewrite> {
    let own = || -> Result<Chosen<'b>, NoRewrite> {
        match edges_of(become_) {
            edges if edges.len() > 1 => Err(NoRewrite::SeveralEdges(edges)),
            _ => Ok(Chosen { mapping: become_, events_spent: false, changed: become_.changed.iter().cloned().collect() }),
        }
    };
    let Some(by_event) = become_.by_event.as_ref().filter(|b| !b.is_empty()) else { return own() };
    let named = heard_events(statement, become_)?.unwrap_or_default();
    let ways: Vec<Option<&SettingsBecome>> = named.iter().map(|event| by_event.get(event)).collect();
    if ways.iter().all(Option::is_none) {
        return own();
    }
    // An event the mapping does not name lands where a listen leaving
    // `events` out does, so it is one more edge only where that is another.
    let mut edges: Vec<String> = Vec::new();
    for way in &ways {
        for edge in edges_of(way.unwrap_or(become_)) {
            if !edges.contains(&edge) {
                edges.push(edge);
            }
        }
    }
    if edges.len() > 1 {
        return Err(NoRewrite::SeveralEdges(edges));
    }
    let unnamed: Vec<String> = named.iter().zip(&ways).filter(|(_, w)| w.is_none()).map(|(event, _)| event.clone()).collect();
    if !unnamed.is_empty() {
        return Err(NoRewrite::UnmappedEvents { unnamed, events: by_event.keys().cloned().collect() });
    }
    // Events of one edge whose mappings differ only by what one compares
    // besides (Slack's `message` and `app_mention`: a mention is a message
    // that names the app) were heard together as the mapping that narrows
    // least.
    let ways: Vec<&SettingsBecome> = ways.into_iter().flatten().collect();
    let mut changed: Vec<String> = Vec::new();
    for note in ways.iter().filter_map(|way| way.changed.as_ref()) {
        if !changed.contains(note) {
            changed.push(note.clone());
        }
    }
    match ways.iter().find(|least| ways.iter().all(|way| narrows_no_more(least, way))) {
        Some(least) => Ok(Chosen { mapping: least, events_spent: !least.keys.contains_key(EVENTS_KEY), changed }),
        None => Err(NoRewrite::Unmapped),
    }
}

/// The mapping a listen takes (`chosen`).
struct Chosen<'b> {
    mapping: &'b SettingsBecome,
    /// Its `events` were spent choosing the mapping, so compare nothing.
    events_spent: bool,
    /// What the chosen mappings say the traversal hears otherwise.
    changed: Vec<String>,
}

/// Each edge a mapping's events arrive on, as a message names it.
fn edges_of(way: &SettingsBecome) -> Vec<String> {
    std::iter::once(&way.path).chain(way.also_arrives_on.iter().flatten()).map(|path| edge_named(path)).collect()
}

/// Whether a listen taking `least` hears at least what one taking `way`
/// does: one traversal, and every key `least` compares compared alike by
/// `way`.
fn narrows_no_more(least: &SettingsBecome, way: &SettingsBecome) -> bool {
    least.path == way.path
        && least.aliases == way.aliases
        && least.param_from == way.param_from
        && least.field_change == way.field_change
        && least.keys.iter().all(|(name, key)| way.keys.get(name) == Some(key))
}

/// The events a settings listen hears: those its `events` names, else what
/// its mapping says leaving `events` out heard. None: every event (nothing says otherwise).
fn heard_events(statement: &ListenDeclaration, become_: &SettingsBecome) -> Result<Option<Vec<String>>, NoRewrite> {
    Ok(match statement.config.iter().find(|a| a.name == EVENTS_KEY) {
        Some(arg) => Some(match expression_of_slot(&arg.value).map_err(|_| NoRewrite::Unmapped)? {
            Expression::Static { value: StaticValue::String(event) } => vec![event],
            Expression::List { elements } => elements
                .iter()
                .map(|e| match e {
                    ListElement::Expression(Expression::Static { value: StaticValue::String(event) }) => Ok(event.clone()),
                    _ => Err(NoRewrite::Unmapped),
                })
                .collect::<Result<_, _>>()?,
            _ => return Err(NoRewrite::Unmapped),
        }),
        None => become_.keys.get(EVENTS_KEY).and_then(|k| k.absent.as_ref()).map(|heard| heard.texts().to_vec()),
    })
}

/// The edge a mapping's path ends on, as a message names it: by its name
/// alone when the path is one hop (`Messages`), else by the whole path, since
/// two paths may end on edges of one name (an invoice's `Changes` and a
/// charge's: `-[:Invoices]->-[:Changes]->`).
fn edge_named(path: &[String]) -> String {
    match path {
        [edge] => edge.clone(),
        _ => path.iter().map(|edge| format!("-[:{}]->", spell_name(edge))).collect(),
    }
}

/// The settings listen as the traversal its module maps it to. A `type` key
/// (`payload: <T>`) becomes the type stated after the traversal
/// (`-[:Requests]-><T>`). A key the listen leaves out is compared with what
/// leaving it out meant (`absent`), or the rewrite would widen the listen.
fn rewrite_of(statement: &ListenDeclaration, become_: &SettingsBecome, from: &Narrowing) -> Result<Rewrite, NoRewrite> {
    let Chosen { mapping: become_, events_spent, changed } = chosen(statement, become_)?;
    let schema = from.schema;
    let consumed = consumed_hops(become_, from.positioned);
    let mut conjuncts: Vec<Vec<Expression>> = vec![Vec::new(); become_.path.len()];
    let mut landing = None;
    for arg in &statement.config {
        if [SUPPRESS_SELF_KEY, EVERY_KEY, POLL_INTERVAL_KEY].contains(&arg.name.as_str()) || (events_spent && arg.name == EVENTS_KEY) {
            continue;
        }
        if become_.field_change.as_ref().is_some_and(|change| [&change.field, &change.becomes].contains(&&arg.name)) {
            continue;
        }
        let key = become_.keys.get(&arg.name).ok_or(NoRewrite::Unmapped)?;
        if key.hop < consumed {
            continue;
        }
        if key.hop >= become_.path.len() {
            return Err(NoRewrite::Unmapped);
        }
        match key.op {
            // The landing's type is stated after the traversal, which ends on the hop it types.
            KeyOp::Type if arg.is_type == Some(true) && key.hop + 1 == become_.path.len() => {
                let raw = arg.value.raw.trim();
                landing = Some(format!("<{}>", raw.strip_prefix('<').and_then(|r| r.strip_suffix('>')).unwrap_or(raw)));
            }
            KeyOp::Type => return Err(NoRewrite::Unmapped),
            _ if key.field.is_none() || arg.is_type == Some(true) => return Err(NoRewrite::Unmapped),
            _ => {
                let written = written_values(key, &expression_of_slot(&arg.value).map_err(|_| NoRewrite::Unmapped)?)?;
                if matches!(written, Written::Nothing) {
                    continue;
                }
                for (field, op) in compared(key) {
                    conjuncts[key.hop].push(comparison(key, field, op, &written).ok_or(NoRewrite::Unmapped)?);
                }
            }
        }
    }
    let written = |name: &str| (events_spent && name == EVENTS_KEY) || statement.config.iter().any(|a| a.name == name);
    for (_, key) in become_.keys.iter().filter(|(name, _)| !written(name)) {
        let Some(meant) = key.absent.clone() else { continue };
        if key.hop < consumed {
            continue;
        }
        let comparison = absent_comparison(key, &meant).ok_or(NoRewrite::Unmapped)?;
        conjuncts.get_mut(key.hop).ok_or(NoRewrite::Unmapped)?.push(comparison);
    }
    let kept = &become_.path[consumed.min(become_.path.len())..];
    if kept.is_empty() {
        return Err(NoRewrite::Unmapped);
    }
    let landed = |hop: usize| become_.path.get(..=hop).and_then(|path| landing_of(schema, path)).and_then(|landing| schema.positions.get(landing));
    let spell_path = |conjuncts: &[Vec<Expression>]| -> Result<String, NoRewrite> {
        let mut path = spell_name(&statement.instance);
        for (offset, edge) in kept.iter().enumerate() {
            let hop = consumed + offset;
            let mut where_ = conjuncts[hop].clone();
            let alias = become_.aliases.get(hop).ok_or(NoRewrite::Unmapped)?;
            let hop_text = match where_.len() {
                0 => format!("-[:{}]->", spell_name(edge)),
                1 => format!("-[{}:{} WHERE {}]->", spell_name(alias), spell_name(edge), spell_on(&where_.remove(0), Some(alias), landed(hop))),
                _ => format!("-[{}:{} WHERE {}]->", spell_name(alias), spell_name(edge), spell_on(&Expression::Logical { op: LogicalOp::And, operands: where_ }, Some(alias), landed(hop))),
            };
            path.push_str(&hop_text);
        }
        path.push_str(landing.as_deref().unwrap_or_default());
        Ok(path)
    };
    let changed_field = match &become_.field_change {
        Some(change) => {
            // The row's field as the module types it, on the path without the
            // field's own comparisons (they narrow nothing the landing is
            // typed by): a list that is never absent is never null, so a test
            // of it for null is left out, keeping the run's answer.
            let probe = spell_path(&conjuncts)?;
            let never_absent = |field: &str| {
                walked_landing(schema, &probe)
                    .and_then(|(landing, _)| held_field(schema, &landing, &change.current, field).ok().map(|(_, declared)| is_list_never_absent(&Ty::from_schema(declared))))
                    .unwrap_or(false)
            };
            field_change(statement, change, become_.aliases.get(change.hop).ok_or(NoRewrite::Unmapped)?, &never_absent)?
        }
        None => None,
    };
    if let (Some(change), Some((_, comparisons))) = (&become_.field_change, &changed_field) {
        conjuncts.get_mut(change.hop).ok_or(NoRewrite::Unmapped)?.extend(comparisons.iter().cloned());
    }
    if !unbounded_hops(schema, &become_.path, consumed, &conjuncts).is_empty() {
        return Err(NoRewrite::Unbounded);
    }
    if let Some(reason) = refused_literal(schema, &become_.path, &conjuncts, from.refusal) {
        return Err(NoRewrite::Refused(reason));
    }
    let host_judged = untaken_ors(schema, &become_.path, &conjuncts);
    let path = spell_path(&conjuncts)?;
    // Where the host narrowed the path's hops by their WHEREs, the landing
    // is the narrowed type (one table's changes). Narrowed or not, its rows
    // hold the compared field or the rewrite would not check.
    let walked = walked_landing(schema, &path);
    let mut uncompared = None;
    if let (Some(change), Some((field, _))) = (&become_.field_change, &changed_field) {
        let Some((landing, narrowed)) = &walked else {
            return Err(NoRewrite::Refused(format!("the record type its changes land on is not known, so `{field}` cannot be checked")));
        };
        let (row, declared) = held_field(schema, landing, &change.current, field).map_err(|reason| match narrowed {
            true => NoRewrite::Refused(reason),
            false => NoRewrite::Unnarrowed { reason: format!("{reason}, and its table is not narrowed to one whose rows hold it"), path: path.clone() },
        })?;
        if !compared_by_value(declared) {
            // Typed as a walked row's field is, so a record it holds is named by its type, not as data.
            let instance = crate::types::declared::schema_instance("", schema.clone());
            let at = crate::types::position::FieldOf { key: Some(row), holder: schema.positions.get(row), name: field, declared };
            uncompared = Some(uncompared_note(field, &spell_type(&crate::types::position::field_in(&instance, at))));
        }
    }
    let narrowed = walked.filter(|(_, narrowed)| *narrowed).map(|(landing, _)| landing);
    // One hop off the connection is the edge's own address; a longer path
    // is typed by the record it lands on (a path is not a type's address).
    let param_type = match (kept, narrowed) {
        ([edge], _) => format!("<{}-[:{}]->>", spell_name(&statement.instance), spell_name(edge)),
        // A landing is written by the name it shows, where that name stands for it alone.
        (_, Some(landing)) => {
            let written = crate::types::position::name_written_for(schema, &landing).ok_or(NoRewrite::Unmapped)?;
            format!("<{}-[:{}]->>", spell_name(&statement.instance), spell_name(written))
        }
        _ => {
            let landing = landing_of(schema, kept).ok_or(NoRewrite::Unmapped)?;
            let written = crate::types::position::name_written_for(schema, landing).ok_or(NoRewrite::Unmapped)?;
            format!("<{}-[:{}]->>", spell_name(&statement.instance), spell_name(written))
        }
    };
    Ok(Rewrite { path, param_type, param_from: become_.param_from.clone(), host_judged, uncompared, changed })
}

/// What a listen's `field` and `becomes` compare (`fieldChange`), on the
/// hop's alias: the field alone changed, or came to hold the value. A value
/// with no field compares nothing, as 0.12's did not. The field as written.
fn field_change(statement: &ListenDeclaration, change: &FieldChange, alias: &str, never_absent: &dyn Fn(&str) -> bool) -> Result<Option<(String, Vec<Expression>)>, NoRewrite> {
    let literal = |key: &str| -> Result<Option<StaticValue>, NoRewrite> {
        let Some(arg) = statement.config.iter().find(|a| a.name == key) else { return Ok(None) };
        match expression_of_slot(&arg.value).map_err(|_| NoRewrite::Unmapped)? {
            Expression::Static { value: StaticValue::Null } => Err(NoRewrite::Unmapped),
            Expression::Static { value } if arg.is_type != Some(true) => Ok(Some(value)),
            _ => Err(NoRewrite::Unmapped),
        }
    };
    let Some(field) = literal(&change.field)? else { return Ok(None) };
    let StaticValue::String(field) = field else { return Err(NoRewrite::Unmapped) };
    let read = |row: &str| Expression::Traverse {
        alias_root: Some(alias.to_string()),
        steps: Vec::new(),
        expression: Box::new(Expression::Traverse {
            alias_root: Some(row.to_string()),
            steps: Vec::new(),
            expression: Box::new(Expression::Property { property_type_id: field.clone(), field_only: true }),
            optional: false,
        }),
        optional: false,
    };
    let compare = |op, left, right| Expression::Compare { op, left: Box::new(left), right: Box::new(right) };
    let null = || Expression::Static { value: StaticValue::Null };
    // A row is absent on one side of a change (a created row has no
    // previous), and a field is never read through an absent row: each read
    // follows the test that its row exists.
    let exists = |row: &str| compare(FilterOperator::Neq, Expression::EdgeProperty { property_type_id: row.to_string(), field_only: true }, null());
    let missing = |row: &str| Expression::Not { expression: Box::new(exists(row)) };
    let and = |operands| Expression::Logical { op: LogicalOp::And, operands };
    let or = |operands| Expression::Logical { op: LogicalOp::Or, operands };
    let (current, previous) = (change.current.as_str(), change.previous.as_str());
    let comparisons = match literal(&change.becomes)? {
        // 0.12 compared the field on both sides, an absent row's as absent:
        // a created row with the field set changed it, as a deleted one did.
        // A field that is never absent (a list Airtable fills with `[]`) is
        // set on every row there is: its test for null, always true, is left
        // out, as the check refuses it.
        None => {
            let set = |row: &str| (!never_absent(&field)).then(|| compare(FilterOperator::Neq, read(row), null()));
            vec![or(vec![
                and(vec![exists(current), exists(previous), compare(FilterOperator::Neq, read(current), read(previous))]),
                and([exists(current), missing(previous)].into_iter().chain(set(current)).collect()),
                and([missing(current), exists(previous)].into_iter().chain(set(previous)).collect()),
            ])]
        }
        Some(value) => vec![
            exists(current),
            compare(FilterOperator::Eq, read(current), Expression::Static { value: value.clone() }),
            or(vec![missing(previous), compare(FilterOperator::Neq, read(previous), Expression::Static { value })]),
        ],
    };
    Ok(Some((field, comparisons)))
}

/// The record type a rewritten traversal lands on, narrowed where the host
/// narrowed its hops by their WHEREs (`refinements`), and whether any was:
/// read off the traversal as it is spelled, so each hop's WHERE is keyed as
/// a check of the rewrite keys it.
pub(crate) fn walked_landing(schema: &InstanceSchema, path: &str) -> Option<(String, bool)> {
    let refinements = schema.refinements.as_ref();
    let Expression::Traverse { steps, .. } = crate::slots::expression_of_text(&format!("{path}.`__probe__`")).ok()? else { return None };
    let mut at: Option<String> = None;
    let mut narrowed = false;
    for step in &steps {
        let TraversalStep::Edge(edge) = step else { return None };
        let target = match &at {
            None => schema.collections.get(&edge.edge_type_id)?.target.clone(),
            Some(position) => schema.positions.get(position)?.edges.get(&edge.edge_type_id)?.target.clone(),
        };
        let refined = edge.expression_filter.as_deref().zip(refinements).and_then(|(filter, refinements)| {
            let key = movement_parser::catalog::helpers::refinement_key(&target, &serde_json::to_value(filter).ok()?);
            refinements.get(&key).cloned()
        });
        narrowed |= refined.is_some();
        at = Some(refined.unwrap_or(target));
    }
    at.map(|landing| (landing, narrowed))
}

/// `field` as the row a landing's `current` field holds declares it, with
/// the row's key, or why it holds none: by the names the row has, each type
/// by the name it shows.
fn held_field<'s>(schema: &'s InstanceSchema, landing: &str, current: &str, field: &str) -> Result<(&'s str, &'s FieldType), String> {
    let shown = |key: &str| crate::types::position::shown_name(schema, key).to_string();
    let held = schema.positions.get(landing).and_then(|p| p.properties.get(current)).ok_or_else(|| format!("{} has no field `{current}` holding its row", shown(landing)))?;
    let row = held_position(held).ok_or_else(|| format!("{}'s `{current}` holds no row", shown(landing)))?;
    let fields = &schema.positions.get(row).ok_or_else(|| format!("{row} is not described"))?.properties;
    let declared = fields.get(field).ok_or_else(|| {
        let names: Vec<String> = fields.keys().map(|name| format!("`{name}`")).collect();
        format!("{} has no field `{field}` (its fields: {})", shown(row), names.join(", "))
    })?;
    Ok((row, declared))
}

/// Whether a listen compares two values of `field` by what they hold: a
/// scalar, or a list of scalars (compared as sets). A file, a json value or
/// a structure is compared by identity, so two copies of one are unequal.
fn compared_by_value(field: &FieldType) -> bool {
    use movement_parser::catalog::types::Scalar;
    let scalar = |field: &FieldType| match field {
        FieldType::Scalar(scalar) => !matches!(scalar, Scalar::File | Scalar::Json),
        FieldType::Composite(Composite::Enum { .. } | Composite::Owned { .. }) => true,
        FieldType::Composite(Composite::Branded { of, .. }) => compared_by_value(of),
        FieldType::Composite(_) => false,
    };
    match field {
        FieldType::Composite(Composite::MaybeAbsent { of } | Composite::Branded { of, .. }) => compared_by_value(of),
        FieldType::Composite(Composite::List { of, .. }) => scalar(of),
        other => scalar(other),
    }
}

/// The position a `record` field holds, through a maybe-absent one.
fn held_position(field: &FieldType) -> Option<&str> {
    match field {
        FieldType::Composite(Composite::MaybeAbsent { of }) => held_position(of),
        FieldType::Composite(Composite::Record { position: Some(PositionRef::Position { position }) }) => Some(position),
        _ => None,
    }
}

/// A key's value as written: one literal, or a list of them, each spelled
/// as its field holds it; or nothing to compare, where a value narrowed
/// nothing (a list holding one hears everything too).
enum Written {
    One(StaticValue),
    Many(Vec<StaticValue>),
    Nothing,
}

fn written_values(key: &KeyBecomes, value: &Expression) -> Result<Written, NoRewrite> {
    let spelled = |raw: &StaticValue| mapped(key, raw).ok_or(NoRewrite::Unmapped);
    match value {
        Expression::Static { value: raw } => Ok(spelled(raw)?.map_or(Written::Nothing, Written::One)),
        Expression::List { elements } => {
            let spelled = elements
                .iter()
                .map(|e| match e {
                    ListElement::Expression(Expression::Static { value: raw }) => spelled(raw),
                    _ => Err(NoRewrite::Unmapped),
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(spelled.into_iter().collect::<Option<Vec<_>>>().map_or(Written::Nothing, Written::Many))
        }
        _ => Err(NoRewrite::Unmapped),
    }
}

/// The field the key compares, and how.
fn compared(key: &KeyBecomes) -> Vec<(&str, KeyOp)> {
    key.field.as_deref().map(|field| (field, key.op)).into_iter().collect()
}

/// `field` compared with the written value by `op`: `==` and `!=` take
/// one value, `IN` a list (one value by `==`), `CONTAINS` either (several
/// an OR). None for a value the op does not compare.
fn comparison(key: &KeyBecomes, field: &str, op: KeyOp, written: &Written) -> Option<Expression> {
    let on = KeyBecomes { field: Some(field.to_string()), ..key.clone() };
    let one = |value: &StaticValue| Expression::Static { value: value.clone() };
    match (op, written) {
        (KeyOp::Eq | KeyOp::In, Written::One(value)) => Some(compare_on(&on, FilterOperator::Eq, one(value))),
        // `events: ["app_mention"]` names one event in a list: an `eq` key
        // compares the one value its list spells.
        (KeyOp::Eq, Written::Many(values)) if values.first().is_some_and(|first| values.iter().all(|v| v == first)) => Some(compare_on(&on, FilterOperator::Eq, one(&values[0]))),
        (KeyOp::Neq, Written::One(value)) => Some(compare_on(&on, FilterOperator::Neq, one(value))),
        (KeyOp::In, Written::Many(values)) => {
            let elements = values.iter().map(|v| ListElement::Expression(one(v))).collect();
            Some(compare_on(&on, FilterOperator::In, Expression::List { elements }))
        }
        (KeyOp::Contains, Written::One(value)) => any_contains(&on, vec![value.clone()]),
        (KeyOp::Contains, Written::Many(values)) => any_contains(&on, values.clone()),
        (KeyOp::Eq | KeyOp::Neq | KeyOp::Type, _) | (_, Written::Nothing) => None,
    }
}

/// The comparison what omitting `key` meant is: one value by `==`, a list
/// by `IN` (or by `==` on an `eq` key, when it holds one).
fn absent_comparison(key: &KeyBecomes, meant: &SettingsValue) -> Option<Expression> {
    let on = KeyBecomes { field: key.absent_field.clone().or_else(|| key.field.clone()), ..key.clone() };
    let key = &on;
    key.field.as_ref()?;
    let items = meant.texts().iter().map(|t| mapped(key, &StaticValue::String(t.clone())).flatten()).collect::<Option<Vec<_>>>()?;
    match (key.op, meant, items.as_slice()) {
        (KeyOp::Eq | KeyOp::In, SettingsValue::One(_), [only]) | (KeyOp::Eq, SettingsValue::Many(_), [only]) => {
            Some(compare_on(key, FilterOperator::Eq, Expression::Static { value: only.clone() }))
        }
        (KeyOp::Neq, _, [only]) => Some(compare_on(key, FilterOperator::Neq, Expression::Static { value: only.clone() })),
        (KeyOp::In, SettingsValue::Many(_), _) => {
            let elements = items.into_iter().map(|v| ListElement::Expression(Expression::Static { value: v })).collect();
            Some(compare_on(key, FilterOperator::In, Expression::List { elements }))
        }
        (KeyOp::Contains, _, _) => any_contains(key, items),
        _ => None,
    }
}

/// The record type each hop of `path` lands on, walked from the
/// connection's root; `None` from the first hop the schema lacks.
fn hop_targets<'s>(schema: &'s InstanceSchema, path: &[String]) -> Vec<Option<&'s str>> {
    let mut from: Option<&str> = None;
    path.iter()
        .map(|edge| {
            let target = match from {
                None => schema.collections.get(edge).map(|c| c.target.as_str()),
                Some(position) => schema.positions.get(position).and_then(|p| p.edges.get(edge)).map(|e| e.target.as_str()),
            };
            from = target;
            target
        })
        .collect()
}

/// The checker's refusal of the first text literal a rewritten comparison
/// gives a field whose owned type would refuse it (`"Deals"` for an
/// `InboxKey`): a rewrite never writes what then fails to check.
fn refused_literal(schema: &InstanceSchema, path: &[String], conjuncts: &[Vec<Expression>], refusal: &dyn Fn(&OwnedScalar, &str) -> Option<String>) -> Option<String> {
    let targets = hop_targets(schema, path);
    conjuncts.iter().zip(targets).find_map(|(hop, target)| {
        let position = schema.positions.get(target?)?;
        hop.iter().find_map(|comparison| {
            let Expression::Compare { left, right, .. } = comparison else { return None };
            let Expression::Property { property_type_id: field, .. } = &**left else { return None };
            let ty = Ty::from_schema(position.properties.get(field)?);
            let Ty::Owned(owned) = strip_absent(&ty) else { return None };
            let literals: Vec<&String> = match &**right {
                Expression::Static { value: StaticValue::String(literal) } => vec![literal],
                Expression::List { elements } => elements
                    .iter()
                    .filter_map(|e| match e {
                        ListElement::Expression(Expression::Static { value: StaticValue::String(literal) }) => Some(literal),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            literals.into_iter().find_map(|literal| refusal(owned, literal))
        })
    })
}

/// The fields whose rewritten OR (a key's several values) the hop's module
/// does not take, by the checker's own split.
fn untaken_ors(schema: &InstanceSchema, path: &[String], conjuncts: &[Vec<Expression>]) -> Vec<String> {
    let mut from: Option<&str> = None;
    let mut fields: Vec<String> = Vec::new();
    for (hop, edge) in path.iter().enumerate() {
        let view = match from {
            None => schema.collections.get(edge).map(|c| (EdgeView::of_collection(edge, "", c), c.target.as_str())),
            Some(position) => schema.positions.get(position).and_then(|p| p.edges.get(edge)).map(|e| (EdgeView::of_edge(edge, "", e), e.target.as_str())),
        };
        let Some((view, target)) = view else { break };
        let Some(position) = schema.positions.get(target) else { break };
        for or in conjuncts[hop].iter().filter(|c| matches!(c, Expression::Logical { op: LogicalOp::Or, .. })) {
            let taken = split_where(or, None, &view, position).is_ok_and(|split| split.checked.is_empty());
            let field = match or {
                Expression::Logical { operands, .. } => operands.first().and_then(|o| match o {
                    Expression::Compare { left, .. } => match &**left {
                        Expression::Property { property_type_id, .. } => Some(property_type_id.clone()),
                        _ => None,
                    },
                    _ => None,
                }),
                _ => None,
            };
            if let Some(field) = field.filter(|f| !taken && !fields.contains(f)) {
                fields.push(field);
            }
        }
        from = Some(target);
    }
    fields
}

/// The kept hops that would range over an edge their module declares
/// unbounded (`bounded: false`) with nothing written on a field that bounds
/// it, each with the field that would: the settings left out what the 0.13
/// listen must say (a cron listen with no schedule), so there is no rewrite
/// to offer.
fn unbounded_hops(schema: &InstanceSchema, path: &[String], consumed: usize, conjuncts: &[Vec<Expression>]) -> Vec<(usize, String)> {
    let mut from: Option<&str> = None;
    let mut unbounded = Vec::new();
    for (hop, edge) in path.iter().enumerate() {
        let declared = match from {
            None => schema.collections.get(edge).map(|c| (c.bounded, c.bounded_by.as_deref(), c.target.as_str())),
            Some(position) => schema.positions.get(position).and_then(|p| p.edges.get(edge)).map(|e| (e.bounded, e.bounded_by.as_deref(), e.target.as_str())),
        };
        let Some((bounded, bounded_by, target)) = declared else { return unbounded };
        let reads_bound = |c: &Expression| matches!(c, Expression::Compare { left, .. } if matches!(&**left, Expression::Property { property_type_id, .. } if bounded_by.unwrap_or_default().contains(property_type_id)));
        if hop >= consumed && bounded == Some(false) && !conjuncts[hop].iter().any(reads_bound) {
            unbounded.push((hop, bounded_by.and_then(<[String]>::first).cloned().unwrap_or_default()));
        }
        from = Some(target);
    }
    unbounded
}

/// A settings value as its key's field holds it: spelled by its `values`
/// (a text by its text, `true` and `false` by theirs), lowercased where 0.12
/// compared it so. `Some(None)`: a value that narrowed nothing. None: one
/// its values do not spell, or `null`.
fn mapped(key: &KeyBecomes, raw: &StaticValue) -> Option<Option<StaticValue>> {
    let looked_up = |text: &str| key.values.as_ref().map(|values| values.get(text));
    let spelled = match raw {
        StaticValue::Null => return None,
        StaticValue::String(text) => match looked_up(text) {
            Some(spelled) => spelled?.clone(),
            None => SpelledValue::Text(text.clone()),
        },
        StaticValue::Bool(flag) => looked_up(&flag.to_string()).flatten().cloned().unwrap_or(SpelledValue::Flag(*flag)),
        other => return Some(Some(other.clone())),
    };
    Some(match spelled {
        SpelledValue::Text(text) if key.lowercase == Some(true) => Some(StaticValue::String(text.to_lowercase())),
        SpelledValue::Text(text) => Some(StaticValue::String(text)),
        SpelledValue::Flag(flag) => Some(StaticValue::Bool(flag)),
        SpelledValue::Nothing => None,
    })
}

/// `field CONTAINS value` for one value; for several, the OR of them (a
/// list field holding any of them). None for no value.
fn any_contains(key: &KeyBecomes, values: Vec<StaticValue>) -> Option<Expression> {
    let mut each: Vec<Expression> = values.into_iter().map(|value| compare_on(key, FilterOperator::Contains, Expression::Static { value })).collect();
    match each.len() {
        0 => None,
        1 => each.pop(),
        _ => Some(Expression::Logical { op: LogicalOp::Or, operands: each }),
    }
}

fn compare_on(key: &KeyBecomes, op: FilterOperator, right: Expression) -> Expression {
    let field = Expression::Property { property_type_id: key.field.clone().unwrap_or_default(), field_only: true };
    Expression::Compare { op, left: Box::new(field), right: Box::new(right) }
}

/// The leading hops the connection's construction already stands on: each
/// one a key of the mapping names that the connection is positioned by
/// (`connect airtable … { base: "Hiring" }`): the rewrite leaves them
/// out.
fn consumed_hops(become_: &SettingsBecome, positioned: &dyn Fn(&str) -> bool) -> usize {
    (0..become_.path.len()).take_while(|hop| become_.keys.iter().any(|(key, b)| b.hop == *hop && positioned(key))).count()
}

/// The record type the kept path lands on, walked from the connection's root.
fn landing_of<'s>(schema: &'s InstanceSchema, kept: &[String]) -> Option<&'s str> {
    let (first, rest) = kept.split_first()?;
    let mut at = schema.collections.get(first)?.target.as_str();
    for edge in rest {
        at = schema.positions.get(at)?.edges.get(edge)?.target.as_str();
    }
    Some(at)
}

/// The mapping's path with no WHEREs but the bound an unbounded hop must
/// name (`inbox-[e:Emails WHERE e.Key == "…"]->`): what the author narrows
/// by hand when the settings cannot be rewritten.
fn bare_path(instance: &str, become_: &SettingsBecome, positioned: &dyn Fn(&str) -> bool, schema: Option<&InstanceSchema>) -> String {
    let consumed = consumed_hops(become_, positioned);
    let unbounded = schema.map(|schema| unbounded_hops(schema, &become_.path, consumed, &vec![Vec::new(); become_.path.len()])).unwrap_or_default();
    let hops: String = become_
        .path
        .iter()
        .enumerate()
        .skip(consumed)
        .map(|(hop, edge)| match (unbounded.iter().find(|(h, _)| *h == hop), become_.aliases.get(hop)) {
            (Some((_, field)), Some(alias)) if !field.is_empty() => {
                format!("-[{}:{} WHERE {}.{} == \"…\"]->", spell_name(alias), spell_name(edge), spell_name(alias), spell_name(field))
            }
            _ => format!("-[:{}]->", spell_name(edge)),
        })
        .collect();
    if hops.is_empty() { format!("{instance}-[:…]->") } else { format!("{instance}{hops}") }
}
