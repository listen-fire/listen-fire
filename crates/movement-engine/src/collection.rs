//! Collection ops — `MAP`, `FILTER`, `REDUCE`, `GROUPBY`, `KEYBY` — and
//! `MEMBERS(<T>)`: run.ts's `interpretCollectionOp` and `interpretMembers`.
//!
//! An op is one of its statement's calls (`… .c k`): its members run under
//! it, the i-th at `… .c k.i i`. The function is a closure written in
//! place, which captures the scope it is written in, or a movement handed
//! by name, which captures the caller's (from version 3 a named call, on
//! the call depth). Each member binds as `bindValue` binds it — a record
//! as itself — and what the function returns is the member's answer, in the
//! currency it came in: a record as itself, anything else its value.
//!
//! Members run `concurrency` at a time after a first batch of
//! `initialConcurrency` (run.ts `runMembers`), each in a flow of its own:
//! its trace spliced into the enclosing one in member order, its writes
//! ordered under the op's fork by its index, its effects kept apart from
//! the others' by the run's locks. Under
//! `onError: "warn"` or `"ignore"` a member whose function fails is left
//! out (`warn` traces why); a failure that is the run's (its cost cap, the
//! call depth, the call ceiling, a match that found nothing) passes through
//! whatever it says, and stops the op, as the first failure does under
//! `"error"`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use movement_parser::ast::{self, ArmExpression, CallArg, CallStatement, CollectionOp, CollectionOpExpression, Handed, MembersExpression, MovementParam, Statement};
use movement_parser::lowering::expression::{Expression, ObjectMember, StaticValue};

use crate::bindings::{Binding, Scope};
use crate::env::{Trail, ValueBinding};
use crate::js::{Js, JsObject};
use crate::flow::Boundary;
use crate::run::{Address, Failure, Flow, Run, Stop};
use crate::trace::TraceEntry;

/// `CollectionRunSettings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnError {
    Error,
    Warn,
    Ignore,
}

/// The function an op runs over its members.
pub(crate) struct Function {
    params: Vec<MovementParam>,
    body: Vec<Statement>,
    captured: Rc<Scope>,
    /// The body's AST path, where its statements' stamps are keyed.
    path: String,
    /// The file the body is written in, read once from `path`.
    file: crate::program::DeclaringFile,
    /// A function handed by name: a call by that name.
    named: Option<String>,
    /// A closure handed by name: the closure, its body calling it by the
    /// name of its own (`self`).
    closure: Option<Rc<crate::bindings::Closure>>,
    self_name: Option<String>,
    /// A function written in place: `captured` is the scope
    /// it is written in, held by REFERENCE, as every other closure holds
    /// its scope.
    by_reference: bool,
    /// What a park saves as each parameter's type (crate::plugin
    /// `PluginFunction`): none, for parameters the program's text declares,
    /// which the check types.
    held: Vec<crate::bindings::WrittenType>,
}

impl Function {
    /// The path of the closure or the movement declaring it: its
    /// parameters' stamps are keyed under it.
    pub(crate) fn declaration_path(&self) -> &str {
        self.path.strip_suffix("/body").unwrap_or(&self.path)
    }

    /// run.ts `closureScope(fn)`: the scope a member's scopes chain from —
    /// a named closure's own, or a fresh one built from a snapshot.
    pub(crate) fn call_root(&self) -> Rc<Scope> {
        match &self.closure {
            Some(closure) => closure.call_root(),
            None if self.by_reference => self.captured.clone(),
            None => self.captured.fresh_copy(),
        }
    }

    pub(crate) fn params(&self) -> &[MovementParam] {
        &self.params
    }

    pub(crate) fn body_statements(&self) -> &[Statement] {
        &self.body
    }

    pub(crate) fn body_path(&self) -> &str {
        &self.path
    }

    /// The name a function handed by name is called by.
    pub(crate) fn named_call(&self) -> Option<&str> {
        self.named.as_deref()
    }

    fn copy(&self) -> Function {
        Function {
            params: self.params.clone(),
            body: self.body.clone(),
            captured: self.captured.clone(),
            path: self.path.clone(),
            file: self.file.clone(),
            named: self.named.clone(),
            closure: self.closure.clone(),
            self_name: self.self_name.clone(),
            by_reference: self.by_reference,
            held: self.held.clone(),
        }
    }
}

/// A function written in place at `fn_path`: it holds the scope it is
/// written in by REFERENCE, as every other closure does — so a closure its
/// body returns chains up to the live scope, not to a flat copy that no park
/// can tell from a file's.
fn written_in_place(params: Vec<MovementParam>, body: Vec<Statement>, scope: &Rc<Scope>, fn_path: &str) -> Function {
    let path = format!("{fn_path}/closure/body");
    Function { params, body, captured: scope.written_scope(), file: written_in(&path), path, named: None, closure: None, self_name: None, by_reference: true, held: Vec::new() }
}

fn written_in(path: &str) -> crate::program::DeclaringFile {
    crate::program::file_of_path(path).0
}

impl CollectionRun {
    /// The run, for its resume to fill in its members and start.
    pub(crate) fn resumed_copy(&self) -> CollectionRun {
        CollectionRun {
            op: self.op.clone(),
            on_error: self.on_error,
            function: self.function.copy(),
            address: self.address.clone(),
            site: self.site.clone(),
            index: self.index,
            members: self.members.clone(),
            source_trail: self.source_trail.clone(),
            init: self.init.clone(),
            concurrency: self.concurrency,
            initial: self.initial,
            entries: self.entries.clone(),
        }
    }
}

/// `serializeMemberAnswer`: a finished member as its op's frame keeps it.
/// The park names `chain`, the op's live scopes
/// (`memberAnswerPark`); before, the answer is written as it always was.
pub(crate) fn member_answer_export(run: &Run<'_>, answer: Option<&Js>, chain: Option<&[Rc<Scope>]>) -> Result<Js, Failure> {
    Ok(match answer {
        Some(value) => {
            let value = Binding::Value(ValueBinding { value: value.clone(), trail: Some(Trail::default()), many: false });
            let written = match chain {
                Some(chain) => crate::park::serialize_naming_chain(run, &value, chain)?,
                None => crate::park::serialize_alone_plain(run, &value)?,
            };
            crate::env::object_of(vec![("kept", Js::Bool(true)), ("answer", written)])
        }
        None => crate::env::object_of(vec![("kept", Js::Bool(false))]),
    })
}

/// `memberValue`: what a member's function returned, a record as itself; a
/// function that returned nothing answers null for `MAP`.
pub(crate) fn member_answer_in(op: CollectionOp, spelling: &str, flow: Flow, at: &Scope) -> Result<Js, Stop> {
    let returned = match flow {
        Flow::Returned => at.resolve_own(crate::run::RETURN_SLOT),
        Flow::FellThrough => None,
    };
    match returned {
        Some(Binding::Value(value)) => Ok(value.value),
        Some(record) => Ok(crate::record::held(record)),
        None if op == CollectionOp::Map => Ok(Js::Null),
        None => Err(Stop::Thrown(Failure::engine(
            "MOVENG_RUNTIME",
            format!("the function for '{spelling}' returned nothing — the checker should have caught this"),
        ))),
    }
}

/// Where an op is written: as an op (its node's AST path), or as a call of
/// one (version 3; the call and its AST path).
pub(crate) enum OpOrigin {
    Written(String),
    Call { call: CallStatement, path: String },
}

impl OpOrigin {
    /// The AST path of the op's function argument.
    fn fn_path(&self, _expr: &CollectionOpExpression) -> String {
        match self {
            OpOrigin::Written(path) => format!("{path}/fn"),
            OpOrigin::Call { call, path } => format!("{path}/args/{}", call.args.len() - 1),
        }
    }
}

/// One collection op being run (`CollectionRun`): whatever its members and
/// its answer need, whether it started in this segment or is being finished
/// on resume.
pub(crate) struct CollectionRun {
    pub op: Rc<CollectionOpExpression>,
    pub on_error: OnError,
    pub function: Function,
    /// The op's own address, its statement's `call k`: members are `iter i`
    /// under it, and it is the join frame when members park.
    pub address: Address,
    /// The op as its statement's call: the statement its members'
    /// boundaries name, and which call it is.
    pub site: Option<Rc<crate::flow::Site>>,
    pub index: usize,
    pub members: Vec<Js>,
    pub source_trail: Trail,
    /// `REDUCE`'s starting value (null for the other ops).
    pub init: Js,
    /// How many members run at once, and how many the first batch runs.
    pub concurrency: usize,
    pub initial: usize,
    /// Where each member enters as the function's parameters, marked once
    /// before the op read its members. A parked op keeps the mark at its
    /// frame, so a member its resume starts reads the arrivals logged since
    /// that first read too.
    pub entries: crate::waits::ParamEntries,
}

/// `memberLeftOut`: the warning `onError: "warn"` leaves for a member it
/// left out.
pub(crate) fn member_left_out(spelling: &str, index: usize, count: Option<usize>, failure: &Failure) -> TraceEntry {
    let of = count.map_or_else(String::new, |count| format!(" of {count}"));
    TraceEntry::Warning {
        code: "MOVENG_COLLECTION_MEMBER_FAILED".into(),
        message: Some(format!("'{spelling}' left out the member at index {index}{of}, because its function failed: {}", error_message(failure))),
    }
}

/// What a call of a built-in reads as (`readCall`): the op, or
/// `MEMBERS`, or nothing this module runs.
// Handed straight back to its caller and taken apart at once, never stored
// in bulk: boxing the large variant would only add an allocation.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Reading {
    Collection(CollectionOpExpression),
    Members(MembersExpression),
}

/// The retired `sort` by a function key (the tree's `SORTBY`, no typed
/// sort's compare), reached at run time: refused before its members are read.
fn retired_sort(spelling: &str) -> Stop {
    Stop::Thrown(Failure::engine("MOVENG_RUNTIME", crate::eval::retired(spelling)))
}

/// `lookupBuiltin(written)` for the forms this module runs, and `sort` by a function key, which the tree calls `SORTBY`
/// (movement_parser::surface::table::SORT_BY; a typed sort's `SORTBY_NUMBER` and the rest, `keyed_sort`).
fn builtin_form(written: &str) -> Option<Option<CollectionOp>> {
    if movement_parser::surface::table::keyed_sort(written).is_some() {
        return Some(Some(CollectionOp::Sort));
    }
    if let Some(op) = CollectionOp::added(written) {
        return Some(Some(op));
    }
    match crate::js::to_lower_case(written).as_str() {
        "map" => Some(Some(CollectionOp::Map)),
        "filter" => Some(Some(CollectionOp::Filter)),
        "reduce" => Some(Some(CollectionOp::Reduce)),
        "groupby" => Some(Some(CollectionOp::Groupby)),
        "keyby" => Some(Some(CollectionOp::Keyby)),
        "members" => Some(None),
        _ => None,
    }
}

/// The op as the TypeScript spells it in its messages, and a typed sort as
/// its author wrote it (`Number.sort`).
pub(crate) fn spelling(op: &CollectionOpExpression) -> &'static str {
    match (op.op, op.compare) {
        (_, Some(_)) => written(op),
        (CollectionOp::Map, None) => "MAP",
        (CollectionOp::Filter, None) => "FILTER",
        (CollectionOp::Reduce, None) => "REDUCE",
        (CollectionOp::Groupby, None) => "GROUPBY",
        (CollectionOp::Keyby, None) => "KEYBY",
        (CollectionOp::Sort, None) => "sort",
        (added, None) => added.added_name().and_then(movement_parser::surface::table::by_canonical).map_or("a list function", |row| row.current),
    }
}

/// The op as a program of this release writes it (`map`, `List.groupBy`,
/// `Number.sort`): the name its recorded `block` carries.
fn written(op: &CollectionOpExpression) -> &'static str {
    let canonical = match op.compare {
        Some(compare) => movement_parser::surface::table::typed_sort(compare).plain,
        None => spelling(op),
    };
    movement_parser::surface::table::by_canonical(canonical).map_or(canonical, |row| row.current)
}

/// `readCall`'s collection and `MEMBERS` readings of a call whose callee
/// the program does not bind; `None` for any other call.
/// `binds` is the call scope's `binds`.
pub(crate) fn reading(call: &CallStatement, binds: bool) -> Result<Option<Reading>, String> {
    if binds {
        return Ok(None);
    }
    let Some(form) = builtin_form(&call.callee) else { return Ok(None) };
    if call.args.iter().any(|arg| arg.name().is_some()) {
        return Err(format!("'{}' is a built-in, and a built-in takes its arguments in order", call.callee));
    }
    let Some(op) = form else {
        let [CallArg::Type { type_, span, .. }] = call.args.as_slice() else {
            return Err(format!("'{}' takes one type", call.callee));
        };
        return Ok(Some(Reading::Members(MembersExpression { type_: type_.clone(), span: call.span, type_span: *span })));
    };
    if !op.arguments().contains(&call.args.len()) {
        return Err(format!("'{}' is not given the arguments it takes", call.callee));
    }
    let value = |arg: &CallArg| match arg {
        CallArg::Expr { expr, .. } => Ok(expr.clone()),
        CallArg::Call { call, .. } => call.expression.clone().ok_or_else(|| format!("a named call is not a value — bind '{}(…)' first", call.callee)),
        _ => Err("an argument that is not a value".to_string()),
    };
    let source = value(&call.args[0])?;
    // What comes between the collection and the function, in the tree's order.
    let between = if op.takes_second() { 2 } else { 1 };
    let second = if op.takes_second() { Some(value(&call.args[1])?) } else { None };
    let (mut init, mut config) = (None, None);
    if op.carries() {
        if call.args.len() > between + 1 {
            init = Some(value(&call.args[between])?);
        }
    } else if call.args.len() == between + 2 {
        let slot = value(&call.args[between])?;
        if !slot.raw.trim_start().starts_with('{') {
            return Err(format!("'{}' takes its settings as a record written in place", call.callee));
        }
        config = Some(slot);
    }
    let r#fn = match call.args.last().expect("two or three arguments") {
        CallArg::Closure { closure, span, .. } => ArmExpression::Closure { closure: closure.clone(), span: *span },
        CallArg::Expr { expr, .. } => {
            let raw = crate::js::trim(&expr.raw);
            let units: Vec<u16> = movement_parser::util::form::units_vec(raw);
            // A package's member is named by the one dotted name its import
            // binds (`web.fetchUrl`), as the checker reads it.
            let member = |end: usize| (units.get(end) == Some(&u16::from(b'.'))).then(|| movement_parser::scan::scan_name(&units, end + 1)).flatten();
            match movement_parser::scan::scan_name(&units, 0) {
                Some((name, end)) if end == units.len() => ArmExpression::Ref { name, span: expr.span },
                Some((head, end)) if let Some((member, end)) = member(end) && end == units.len() => {
                    ArmExpression::Ref { name: movement_parser::catalog::packages::member_local(&head, &member), span: expr.span }
                }
                _ => return Err(format!("The function for '{}' is a function's name, or a closure — not the expression '{raw}'", call.callee)),
            }
        }
        _ => return Err(format!("The function for '{}' is a function's name, or a closure", call.callee)),
    };
    let compare = movement_parser::surface::table::keyed_sort(&call.callee).flatten();
    Ok(Some(Reading::Collection(CollectionOpExpression { op, source, second, init, config, r#fn, compare, span: call.span })))
}

/// A width the checker read as a positive whole number.
pub(crate) fn width(n: f64) -> usize {
    if n.is_finite() && n >= 1.0 { n as usize } else { 1 }
}

/// `readCollectionConfig` for the settings a record written in place
/// names: what each says, or why it says nothing this engine runs.
pub(crate) fn settings(config: Option<&ast::ExprSlot>) -> Result<(OnError, f64, f64), String> {
    let Some(config) = config else { return Ok((OnError::Error, 1.0, 1.0)) };
    let (on_error, concurrency, initial) = written_settings(config)?;
    let concurrency = concurrency.unwrap_or(1.0);
    Ok((on_error, concurrency, initial.unwrap_or(concurrency)))
}

/// What a settings record written in place says: `onError`, and the
/// `concurrency` and `initialConcurrency` it names, if it names them.
fn written_settings(config: &ast::ExprSlot) -> Result<(OnError, Option<f64>, Option<f64>), String> {
    let lowered = movement_parser::expr::parse_expression(&config.raw)
        .ok()
        .and_then(|tree| movement_parser::lowering::lower_expression(&tree, &config.raw).ok())
        .ok_or("settings that do not lower")?;
    let Expression::Object { entries } = lowered else { return Err("settings that are not a record".into()) };
    let (mut on_error, mut concurrency, mut initial) = (OnError::Error, None, None);
    for entry in entries {
        let ObjectMember::Entry { key, value } = entry else { return Err("a spread in the settings".into()) };
        match (key.as_str(), &value) {
            ("onError", Expression::Static { value: StaticValue::String(mode) }) => {
                on_error = match mode.as_str() {
                    "error" => OnError::Error,
                    "warn" => OnError::Warn,
                    "ignore" => OnError::Ignore,
                    _ => return Err(format!("onError \"{mode}\"")),
                }
            }
            ("concurrency", Expression::Static { value: StaticValue::Number(n) }) => concurrency = Some(n.0),
            ("initialConcurrency", Expression::Static { value: StaticValue::Number(n) }) => initial = Some(n.0),
            (key, _) => return Err(format!("the setting '{key}'")),
        }
    }
    Ok((on_error, concurrency, initial))
}

/// `readSortSettings`: whether `sort`'s settings record asks for
/// descending order; none written is ascending.
pub(crate) fn sort_descending(config: Option<&ast::ExprSlot>) -> Result<bool, String> {
    let Some(config) = config else { return Ok(false) };
    let lowered = movement_parser::expr::parse_expression(&config.raw)
        .ok()
        .and_then(|tree| movement_parser::lowering::lower_expression(&tree, &config.raw).ok())
        .ok_or("settings that do not lower")?;
    let Expression::Object { entries } = lowered else { return Err("settings that are not a record".into()) };
    let mut descending = false;
    for entry in entries {
        match entry {
            ObjectMember::Entry { key, value: Expression::Static { value: StaticValue::String(order) } } if key == "order" && (order == "asc" || order == "desc") => {
                descending = order == "desc";
            }
            ObjectMember::Entry { key, .. } => return Err(format!("the setting '{key}'")),
            ObjectMember::Spread(_) => return Err("a spread in the settings".into()),
        }
    }
    Ok(descending)
}

/// `readCollectionConfig` for `all`'s settings record (`ALL_SETTING_KEYS`):
/// `onError` and `concurrency` only, every arm at once (`arms`) unless it
/// says otherwise.
pub(crate) fn all_settings(config: &ast::ExprSlot, arms: usize) -> Result<(OnError, f64), String> {
    let (on_error, concurrency, initial) = written_settings(config)?;
    if initial.is_some() {
        return Err("the setting 'initialConcurrency'".into());
    }
    Ok((on_error, concurrency.unwrap_or(arms as f64)))
}

impl Run<'_> {
    /// `interpretCollectionOp`: the op opened as its statement's next call
    /// (handing back what it answered before a park, on a re-run), run, and
    /// its answer bound when it is.
    pub(crate) async fn collection(&self, expr: &CollectionOpExpression, binding_name: Option<&str>, scope: &Rc<Scope>, at: &Address, origin: OpOrigin) -> Result<(), Stop> {
        let event = self.begin_call_event().await?;
        let answer = match &event.replayed {
            Some(replayed) => replayed.value.clone(),
            None => {
                let answer = self.run_collection(expr, scope, at, &origin, &event).await?;
                self.finish_call(&event, Some(&answer));
                Some(answer)
            }
        };
        if let Some(name) = binding_name {
            let bound = answer.ok_or_else(|| {
                Stop::Thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!("'{}' returned nothing, so there is no value to bind — the checker should have caught this", spelling(expr)),
                ))
            })?;
            scope.declare(name, bound);
        }
        Ok(())
    }

    async fn run_collection(&self, expr: &CollectionOpExpression, scope: &Rc<Scope>, at: &Address, origin: &OpOrigin, event: &crate::call::CallEvent) -> Result<Binding, Stop> {
        let spelling = spelling(expr);
        if expr.op == CollectionOp::Sort && expr.compare.is_none() {
            return Err(retired_sort(spelling));
        }
        let function = self.collection_function(expr, scope, &origin.fn_path(expr))?;
        let entries = self.parameter_entries(function.declaration_path(), function.params.len()).await?;
        let source = self.evaluate_slot(&expr.source, scope).await?;
        let source_trail = self.trail_or_none(&source.prov, scope);
        let second = match &expr.second {
            Some(second) => Some(self.evaluate_slot(second, scope).await?.value),
            None => None,
        };
        let mut init = match &expr.init {
            Some(init) if expr.op.carries() => self.evaluate_slot(init, scope).await?.value,
            _ => Js::Null,
        };
        // The members the function is run on, prepared once: a park keeps
        // them, so a resume reads the same ones.
        let members = if expr.op == CollectionOp::Range {
            whole_numbers(spelling, &source.value, second.as_ref(), self.input.limits.max_collection_items)?
        } else {
            let mut members = listed(expr.op, spelling, &source.value)?;
            match expr.op {
                // Pairs, to the shorter list.
                CollectionOp::Map2 => {
                    let other = match &second {
                        Some(other) => listed(expr.op, spelling, other)?,
                        None => Vec::new(),
                    };
                    members = members.into_iter().zip(other).map(|(a, b)| Js::array(vec![a, b])).collect();
                }
                CollectionOp::ReduceRight => members.reverse(),
                // The first member starts; `[]` answers absent.
                CollectionOp::Reduce if expr.init.is_none() && !members.is_empty() => init = members.remove(0),
                _ => {}
            }
            members
        };
        let read = if expr.op == CollectionOp::Sort { sort_descending(expr.config.as_ref()).map(|_| (OnError::Error, 1.0, 1.0)) } else { settings(expr.config.as_ref()) };
        let (on_error, concurrency, initial) = read.map_err(|problem| {
            Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'{spelling}' was given settings it cannot run with — the checker should have caught this: {problem}")))
        })?;
        let run = CollectionRun {
            op: Rc::new(expr.clone()),
            on_error,
            function,
            address: self.call_address(event, at),
            site: event.site.clone(),
            index: event.index,
            members,
            source_trail,
            init,
            concurrency: width(concurrency),
            initial: width(initial),
            entries,
        };
        // Recorded, the op says how many members it ran and how many of them
        // the trace follows, as a walk's block does: its members' entries
        // past the cap are not traced, and nothing else would say so.
        self.record_at(&run.address, |recorder| TraceEntry::Members {
            root: written(expr),
            positions: run.members.len(),
            recorded: run.members.len().min(recorder.max_iterations()),
        });
        let answers = vec![None; run.members.len()];
        let indices: Vec<usize> = (0..run.members.len()).collect();
        self.run_members(&run, &indices, answers).await
    }

    /// `runCollectionMembers` / `runMembers`: the members at `indices`, the
    /// op's `concurrency` at a time, each in a flow of its own (its writes
    /// under the op's fork by its index), inside its member boundary. The
    /// first `initialConcurrency` members are a batch of their own, run to
    /// the end before any other starts; the rest take the next member as a
    /// slot frees. Each member's trace joins the enclosing one as soon as
    /// every member before it has finished, so it reads in member order. A
    /// member that parks holds its slot (that slot starts nothing more; the
    /// others go on), nothing past the first batch starts once one of it has
    /// parked, and a paused run starts nothing more once one has; the op then
    /// parks as a join of its parked members, keeping what the others
    /// answered. A member whose function fails under `onError: "warn"` or
    /// `"ignore"` is left out (`warn` traces why, after the member's own
    /// entries); any other failure stops further members starting, and once
    /// those running have finished the earliest member's is the op's.
    pub(crate) async fn run_members(&self, run: &CollectionRun, indices: &[usize], answers: Vec<Option<Option<Js>>>) -> Result<Binding, Stop> {
        let spelling = spelling(&run.op);
        // The members ask the host side by side: what was held goes before
        // any of them starts, so their requests leave in the order they do
        // when each statement's trace goes alone.
        self.hand_over_held().await.map_err(Stop::Thrown)?;
        let fork = self.fork_writes();
        // An op that stops at a member runs one member at a time (it takes no
        // settings), so once an answer stops it nothing after it starts; on a
        // resume, the answers it kept say whether one already has.
        let op = run.op.op;
        let stopped = std::cell::Cell::new(answers.iter().flatten().flatten().any(|answer| stops_at(op, answer)));
        let mut answers = answers;
        // A resumed fold's members woken from their park answered past the
        // run below, so what they carried on from is let go here.
        if answers_only_last(op) {
            let last = answers.iter().rposition(|answer| matches!(answer, Some(Some(_))));
            for answer in answers.iter_mut().take(last.unwrap_or(0)) {
                if let Some(Some(_)) = answer {
                    *answer = Some(None);
                }
            }
        }
        let answers = RefCell::new(answers);
        let parked: RefCell<Vec<usize>> = RefCell::default();
        let failure: RefCell<Option<(usize, Stop)>> = RefCell::default();
        let next = std::cell::Cell::new(0usize);
        let traces: RefCell<Vec<Option<Vec<crate::recording::Traced>>>> = RefCell::new(vec![None; indices.len()]);
        // The flows members ended in, each taken by the next member a slot
        // starts (`member_flow`), so the op copies the running flow once a
        // slot, not once a member.
        let ended: RefCell<Vec<crate::flow::FlowState>> = RefCell::default();
        let spliced = std::cell::Cell::new(0usize);
        let splice = || {
            let mut traces = traces.borrow_mut();
            while spliced.get() < indices.len() {
                let Some(trace) = traces[spliced.get()].take() else { break };
                self.trace.extend(trace);
                spliced.set(spliced.get() + 1);
            }
        };
        // The member at `position` of `indices`; true when it parked.
        let run_one = |position: usize| {
            let fork = &fork;
            let stopped = &stopped;
            let answers = &answers;
            let parked = &parked;
            let failure = &failure;
            let traces = &traces;
            let splice = &splice;
            let ended = &ended;
            async move {
                let index = indices[position];
                let state = self.member_flow(ended.borrow_mut().pop(), fork, index);
                // Read as the member starts: a fold's members run one after
                // another, so the answer before it is already in.
                let before = op.carries().then(|| carried_before(op, &answers.borrow()[..index], &run.init));
                let (carried, earlier) = before.map_or((None, None), |(carried, earlier)| (Some(carried), earlier));
                let (outcome, mut state) = self.in_flow(state, self.member(run, index, carried)).await;
                let mut held = false;
                match outcome {
                    Ok(value) => {
                        if stops_at(op, &value) {
                            stopped.set(true);
                        }
                        let mut answers = answers.borrow_mut();
                        // The fold's answer is read from its last answer
                        // alone, so the one before is let go: answered, with
                        // nothing kept, as a park writes it and a resumed
                        // fold (this engine's or 0.18.2's) reads past it.
                        if answers_only_last(op)
                            && let Some(earlier) = earlier
                        {
                            answers[earlier] = Some(None);
                        }
                        answers[index] = Some(Some(value));
                    }
                    Err(Stop::Parked(_)) => {
                        parked.borrow_mut().push(index);
                        held = true;
                    }
                    Err(Stop::Thrown(failed)) if run.on_error != OnError::Error && is_member_failure(&failed) => {
                        if run.on_error == OnError::Warn {
                            state.trace.push(self.traced(member_left_out(spelling, index, Some(run.members.len()), &failed), None));
                        }
                        answers.borrow_mut()[index] = Some(None);
                    }
                    Err(other) => {
                        let mut failure = failure.borrow_mut();
                        if failure.as_ref().is_none_or(|(earliest, held)| reported_over(&other, index, held, *earliest)) {
                            *failure = Some((index, other));
                        }
                    }
                }
                traces.borrow_mut()[position] = Some(std::mem::take(&mut state.trace));
                ended.borrow_mut().push(state);
                splice();
                held
            }
        };
        // `width` slots, each taking the next member until `end`, a failure,
        // its own member parking, or a paused run's first park.
        let run_batch = |end: usize, width: usize| {
            let run_one = &run_one;
            let next = &next;
            let failure = &failure;
            let parked = &parked;
            let stopped = &stopped;
            async move {
                let slots = width.min(end.saturating_sub(next.get()));
                let slot = || async move {
                    while failure.borrow().is_none() && !stopped.get() && next.get() < end && !(self.limit_paused.get() && !parked.borrow().is_empty()) {
                        let position = next.get();
                        next.set(position + 1);
                        if run_one(position).await {
                            return;
                        }
                    }
                };
                crate::executor::join_all((0..slots).map(|_| slot()).collect()).await;
            }
        };
        if run.initial < run.concurrency {
            run_batch(run.initial.min(indices.len()), run.initial).await;
        }
        if parked.borrow().is_empty() {
            run_batch(indices.len(), run.concurrency).await;
        }
        // A failed op stopped starting members: what the ones that ran did
        // still belongs on the trace, in member order.
        for trace in traces.borrow_mut().iter_mut().skip(spliced.get()) {
            if let Some(trace) = trace.take() {
                self.trace.extend(trace);
            }
        }
        if let Some((_, stop)) = failure.into_inner() {
            return Err(stop);
        }
        let answers = answers.into_inner();
        answers_held(answers.iter().filter(|answer| matches!(answer, Some(Some(_)))).count());
        let parked = parked.into_inner();
        if !parked.is_empty() {
            return Err(self.park_collection_op(run, &answers, parked.len()).await);
        }
        let flat: Vec<Option<Js>> = answers.into_iter().map(Option::flatten).collect();
        self.collection_answer(&run.op, spelling, &run.members, &flat, &run.init, run.source_trail.clone())
    }

    /// One member: its function's body in a scope of its own off what the
    /// function captured, its parameters bound from the member (and for
    /// `REDUCE` what the members before it carried), inside its boundary
    /// and, for a function named, as a call by that name.
    async fn member(&self, run: &CollectionRun, index: usize, carried: Option<Js>) -> Result<Js, Stop> {
        let member = &run.members[index];
        let op = run.op.op;
        let handed = |handed: &Handed| match handed {
            Handed::Carried => carried.clone().unwrap_or_else(|| unreachable!("a fold's member is handed what the members before it carried")),
            // `List.map2`'s members are the pairs it prepared.
            Handed::Member if op == CollectionOp::Map2 => place(member, 0),
            Handed::Member => member.clone(),
            Handed::Second => place(member, 1),
            Handed::Position => Js::Number(index as f64),
        };
        let file = &run.function.file;
        let at = run.function.call_root().child_written_in(file.clone());
        // Its own name is declared where the closure is written.
        if let Some(name) = &run.function.self_name {
            let closure = run.function.closure.clone().expect("a function with a name of its own is a closure");
            let declared = crate::bindings::Declared::at(file.clone(), closure.code.ast.span.start);
            at.declare_at(name.clone(), Binding::Closure(closure), Some(declared));
        }
        let address = run.address.iter(index);
        for (position, param) in run.function.params.iter().enumerate() {
            // `values[name] ?? null`.
            let value = op.handed().get(position).map(handed).filter(|value| !value.is_nullish()).unwrap_or(Js::Null);
            let bound = crate::record::bind_value(value, Some(Trail::default()), false);
            // Recorded, each parameter is set in the member's own scope, as
            // a walk's name is in its iteration's.
            self.record_within(&address, |recorder| TraceEntry::Assign { name: param.name.clone(), value: recorder.admitted(recorder.value(&bound)) });
            let mut declared = crate::bindings::Declared::at(file.clone(), param.span.start);
            if let Some(held) = run.function.held.get(position) {
                declared.written = held.clone();
            }
            at.declare_at(param.name.clone(), bound, Some(declared));
        }
        self.enter_parameters(run.entries.clone(), &run.function.params, &at).await?;
        let body = async {
            let named = run.function.named.as_deref();
            let flow = self.within_named_call(named, self.body(&run.function.body, &at, &address, &run.function.path, 0)).await?;
            self.member_answer(run.op.op, spelling(&run.op), flow, &at)
        };
        match &run.site {
            Some(site) => {
                let next = site.calls.borrow().next;
                let boundary = Boundary::Member { site: site.clone(), index: run.index, next, member: index, op: run.op.clone() };
                self.within_boundary(boundary, body).await
            }
            None => body.await,
        }
    }

    /// `liveAnswerChain`: the live scopes the op's statement
    /// runs in, its file's left out (a file scope is found again by its
    /// file) — what a member's answer names rather than copies, numbered by
    /// their place in the chain, the same on the writing run and the
    /// resuming one.
    pub(crate) fn live_answer_chain(&self, run: &CollectionRun) -> Option<Vec<Rc<Scope>>> {
        let Some(site) = &run.site else { return Some(Vec::new()) };
        Some(site.scope.chain_from_root().into_iter().filter(|scope| !scope.is_file_scope()).collect())
    }

    /// `parkCollectionOp`: some members parked; the op is a pending join at
    /// its own address, keeping what its resume needs (the members it reads,
    /// `REDUCE`'s start, each finished member's answer) at that frame.
    async fn park_collection_op(&self, run: &CollectionRun, answers: &[Option<Option<Js>>], parked: usize) -> Stop {
        let frame = run.address.encode();
        let kept = async {
            if self.serves("park.sink.persistBranchExport") {
                let source = Binding::Value(ValueBinding { value: Js::array(run.members.clone()), trail: Some(run.source_trail.clone()), many: false });
                let init = Binding::Value(ValueBinding { value: run.init.clone(), trail: Some(Trail::default()), many: false });
                let mut state = vec![
                    ("source", crate::park::serialize_alone_plain(self, &source).map_err(Stop::Thrown)?),
                    ("init", crate::park::serialize_alone_plain(self, &init).map_err(Stop::Thrown)?),
                ];
                if let Some(since) = run.entries.since() {
                    state.push(("since", Js::Number(since as f64)));
                }
                let state = crate::env::object_of(state);
                self.persist_branch_export(&frame, &frame, -1, &state).await?;
                for (index, answer) in answers.iter().enumerate() {
                    let Some(answer) = answer else { continue };
                    let exports = member_answer_export(self, answer.as_ref(), self.live_answer_chain(run).as_deref()).map_err(Stop::Thrown)?;
                    self.persist_branch_export(&frame, &run.address.iter(index).encode(), index as i64, &exports).await?;
                }
            }
            self.record_join(&frame, parked).await
        };
        match kept.await {
            Ok(()) => Stop::Parked(frame),
            Err(stop) => stop,
        }
    }

    /// `collectionFunction`: a closure written in place, capturing the scope
    /// it is written in, or a movement by name, capturing the caller's. A
    /// plugin by name is the closure that calls it, written in place.
    pub(crate) fn collection_function(&self, op: &CollectionOpExpression, scope: &Rc<Scope>, fn_path: &str) -> Result<Function, Stop> {
        let spelling = spelling(op);
        match &op.r#fn {
            ArmExpression::Closure { closure, .. } => Ok(written_in_place(closure.params.clone(), closure.body.clone(), scope, fn_path)),
            ArmExpression::Ref { name, span } => match scope.resolve(name) {
                Some(Binding::Closure(closure)) => Ok(Function {
                    params: closure.code.ast.params.clone(),
                    body: closure.code.ast.body.clone(),
                    captured: closure.captured.clone(),
                    file: written_in(&closure.code.path),
                    path: format!("{}/body", closure.code.path),
                    named: Some(name.clone()),
                    self_name: closure.self_name.clone(),
                    closure: Some(closure),
                    by_reference: false,
                    held: Vec::new(),
                }),
                Some(Binding::Movement(declared)) => {
                    let (declaration, path) = self.declaration(&declared)?;
                    Ok(Function {
                        params: declaration.params.clone(),
                        body: declaration.body.clone(),
                        captured: scope.capture_written_in(declared.file.clone()),
                        file: written_in(&path),
                        path,
                        named: Some(name.clone()),
                        closure: None,
                        self_name: None,
                        by_reference: false,
                        held: Vec::new(),
                    })
                }
                Some(Binding::Plugin(registered)) => {
                    let function = self.plugin_as_closure(name, &registered, *span);
                    Ok(Function { held: function.held, ..written_in_place(function.closure.params, function.closure.body, scope, fn_path) })
                }
                other => {
                    let what = other.as_ref().map_or_else(|| "not in scope".to_string(), crate::write::describe_binding);
                    Err(Stop::Thrown(Failure::engine(
                        "MOVENG_RUNTIME",
                        format!("'{name}' is {what}, and '{spelling}' runs a function — the checker should have caught this"),
                    )))
                }
            },
        }
    }

    fn member_answer(&self, op: CollectionOp, spelling: &str, flow: Flow, at: &Scope) -> Result<Js, Stop> {
        member_answer_in(op, spelling, flow, at)
    }

    /// `collectionAnswer`: the op's value from every member's answer, in
    /// member order.
    fn collection_answer(&self, expr: &CollectionOpExpression, spelling: &str, members: &[Js], answers: &[Option<Js>], init: &Js, source: Trail) -> Result<Binding, Stop> {
        let op = expr.op;
        let transformed = Trail { origins: source.origins.clone(), direct: None };
        let value = |value: Js, trail: Trail| Ok(Binding::Value(ValueBinding { value, trail: Some(trail), many: false }));
        match op {
            // The members in the order of what the function answered for
            // each, compared as the typed sort's type: stable, a missing key
            // last whichever the order. The members keep their own trail.
            CollectionOp::Sort => {
                let Some(kind) = expr.compare else { return Err(retired_sort(spelling)) };
                let descending = sort_descending(expr.config.as_ref()).map_err(|problem| {
                    Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'{spelling}' was given settings it cannot run with — the checker should have caught this: {problem}")))
                })?;
                let keys: Vec<Js> = answers.iter().map(|a| a.clone().unwrap_or(Js::Null)).collect();
                let direction = if descending { movement_parser::lowering::expression::OrderDirection::Desc } else { movement_parser::lowering::expression::OrderDirection::Asc };
                let order = crate::order_limit::sort_by_order_key_as(kind, &keys, Some(direction));
                value(Js::array(order.into_iter().map(|i| members[i].clone()).collect()), source)
            }
            CollectionOp::Reduce | CollectionOp::IndexFold | CollectionOp::ReduceRight | CollectionOp::Range => value(carried(answers, init), transformed),
            CollectionOp::FoldUntil => value(carried_by(op, answers, init), transformed),
            CollectionOp::MapFold => {
                let each = answers.iter().flatten().map(|pair| place(pair, 1)).collect();
                value(Js::array(vec![carried_by(op, answers, init), Js::array(each)]), transformed)
            }
            CollectionOp::Map | CollectionOp::IndexMap | CollectionOp::Map2 | CollectionOp::Scan => value(Js::array(answers.iter().flatten().cloned().collect()), transformed),
            CollectionOp::FlatMap => {
                let mut joined = Vec::new();
                for answer in answers.iter().flatten() {
                    match answer {
                        Js::Array(list) => joined.extend(list.items().iter().cloned()),
                        absent if absent.is_nullish() => {}
                        other => {
                            return Err(Stop::Thrown(Failure::engine(
                                "MOVENG_RUNTIME",
                                format!("'{spelling}' joins the lists its function answers, and it answered {} — the checker should have caught this", other.type_of()),
                            )));
                        }
                    }
                }
                value(Js::array(joined), transformed)
            }
            // Cut at the first member whose test did not answer `true`; the
            // members after it were never tested.
            CollectionOp::TakeWhile | CollectionOp::DropWhile | CollectionOp::SplitWhile => {
                let cut = answers.iter().position(|a| !matches!(a, Some(Js::Bool(true)))).unwrap_or(members.len());
                let (kept, rest) = members.split_at(cut.min(members.len()));
                let answer = match op {
                    CollectionOp::TakeWhile => Js::array(kept.to_vec()),
                    CollectionOp::DropWhile => Js::array(rest.to_vec()),
                    _ => Js::array(vec![Js::array(kept.to_vec()), Js::array(rest.to_vec())]),
                };
                value(answer, source)
            }
            // Runs of members whose keys are `==`, as `List.distinct` compares.
            CollectionOp::Chunk => {
                let mut runs: Vec<(Js, Vec<Js>)> = Vec::new();
                for (member, key) in members.iter().zip(answers) {
                    let key = key.clone().unwrap_or(Js::Null);
                    let same = match runs.last() {
                        Some((last, _)) => crate::list_builtins::same(last, &key).map_err(|e| Stop::Thrown(Failure::of_eval(e, spelling)))?,
                        None => false,
                    };
                    match runs.last_mut() {
                        Some((_, run)) if same => run.push(member.clone()),
                        _ => runs.push((key, vec![member.clone()])),
                    }
                }
                value(Js::array(runs.into_iter().map(|(_, run)| Js::array(run)).collect()), source)
            }
            // The language's own truthiness: the function returns a boolean.
            CollectionOp::Filter => {
                let kept = members.iter().zip(answers).filter(|(_, a)| matches!(a, Some(Js::Bool(true)))).map(|(m, _)| m.clone()).collect();
                value(Js::array(kept), source)
            }
            CollectionOp::Groupby | CollectionOp::Keyby => {
                // Each key's place among the filed groups: a map's own lookup
                // looks through every key filed before it.
                let mut places: HashMap<String, usize> = HashMap::new();
                let mut filed: Vec<(String, Vec<Js>)> = Vec::new();
                for (member, answer) in members.iter().zip(answers) {
                    let Some(key) = answer else { continue };
                    let Js::String(key) = key else {
                        // Nothing is what a read answers where the host holds no
                        // value (a field the record leaves empty), which no save
                        // check sees; a value of another type is one the check let through.
                        let message = if key.is_nullish() {
                            format!("'{spelling}' files each member under a text key, and this one answered nothing (a field the record leaves empty answers nothing). Give the key a fallback: `coalesce(r.Field, \"none\")`")
                        } else {
                            format!("'{spelling}' files each member under a text key, and this one answered {} — the checker should have caught this", key.type_of())
                        };
                        return Err(Stop::Thrown(Failure::engine("MOVENG_RUNTIME", message)));
                    };
                    filed_looked_at(1);
                    match places.get(key.as_str()) {
                        Some(_) if op == CollectionOp::Keyby => {
                            return Err(Stop::Thrown(Failure::engine(
                                "MOVENG_RUNTIME",
                                format!("KEYBY says each key names one member, and '{key}' names more than one. Use GROUPBY if a key can have several."),
                            )));
                        }
                        Some(&at) => filed[at].1.push(member.clone()),
                        None => {
                            places.insert(key.to_string(), filed.len());
                            filed.push((key.to_string(), vec![member.clone()]));
                        }
                    }
                }
                let entries = filed
                    .into_iter()
                    .map(|(key, mut group)| {
                        let filed_value = if op == CollectionOp::Keyby { group.pop().expect("a KEYBY key names one member") } else { Js::array(group) };
                        (key, filed_value)
                    })
                    .collect();
                value(Js::object(JsObject::of_distinct_keys(entries)), transformed)
            }
        }
    }

    /// `assertCallDepth` for a function handed to an op by name.
    pub(crate) fn enter_named_call(&self, name: &str) -> Result<(), Stop> {
        self.room_on_the_stack()?;
        let stack = self.call_stack.borrow();
        let limit = self.input.max_call_depth;
        if stack.len().saturating_sub(1) < limit {
            return Ok(());
        }
        Err(Stop::Thrown(Failure::CallDepth { limit, chain: stack.iter().map(|name| name.to_string()).chain(std::iter::once(name.to_string())).collect() }))
    }

    /// `interpretMembers`: a closed type's values in declaration order, as
    /// the check resolved the type (the `resolvedType` stamp on it).
    pub(crate) fn members(&self, expr: &MembersExpression, binding_name: Option<&str>, scope: &Scope) -> Result<(), Stop> {
        use movement_parser::catalog::types::{Composite, FieldType};
        fn choices_of(resolved: FieldType) -> Option<Vec<String>> {
            match resolved {
                FieldType::Composite(Composite::Enum { options, .. }) => Some(options),
                FieldType::Composite(Composite::MaybeAbsent { of }) => choices_of(*of),
                _ => None,
            }
        }
        let stopped = |why: &str| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'MEMBERS(<{}>)' {why}", expr.type_)));
        let resolved = self
            .checked
            .resolved_type(&scope.file_env(), expr.type_span)
            .ok_or_else(|| stopped("has no type from the check, which alone resolves it — check the program again with this release"))?;
        let options = resolved.and_then(choices_of).ok_or_else(|| stopped("names no closed set of values — the checker should have caught this"))?;
        if let Some(name) = binding_name {
            let value = Js::array(options.into_iter().map(Js::str).collect());
            scope.declare(name, Binding::Value(ValueBinding { value, trail: Some(Trail::default()), many: false }));
        }
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    /// Test only: the earlier members' answers each member's start read,
    /// copied or looked through for the carried one (list_scaling_tests).
    pub(crate) static ANSWERS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn answers_read(count: usize) {
    ANSWERS_READ.with(|read| read.set(read.get() + count));
}

#[cfg(not(test))]
fn answers_read(_count: usize) {}

#[cfg(test)]
thread_local! {
    /// Test only: the most members' answers one op held when its members
    /// had all run (list_scaling_tests).
    pub(crate) static ANSWERS_HELD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn answers_held(count: usize) {
    ANSWERS_HELD.with(|held| held.set(held.get().max(count)));
}

#[cfg(not(test))]
fn answers_held(_count: usize) {}

#[cfg(test)]
thread_local! {
    /// Test only: the keys a filing looked at to find a member's group,
    /// and the members it copied to add one (list_scaling_tests).
    pub(crate) static FILED_LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn filed_looked_at(count: usize) {
    FILED_LOOKED_AT.with(|looked| looked.set(looked.get() + count));
}

#[cfg(not(test))]
fn filed_looked_at(_count: usize) {}

/// `carriedBefore`: the last answer a member kept, or the start.
fn carried(answers: &[Option<Js>], init: &Js) -> Js {
    answers.iter().rev().flatten().next().cloned().unwrap_or_else(|| init.clone())
}

/// What an op carries past the members that answered: `List.mapFold`'s
/// is the first place of the last pair, `List.foldUntil`'s the last
/// answer's `value`, every other fold's the last answer itself.
fn carried_by(op: CollectionOp, answers: &[Option<Js>], init: &Js) -> Js {
    carried_of(op, answers.iter().rev().flatten().next(), init)
}

/// What the members before one carried, read in place from the last that
/// answered back: the members left out on the way are passed over, none
/// copied. With it, where that member is: none before it answered, none.
fn carried_before(op: CollectionOp, answers: &[Option<Option<Js>>], init: &Js) -> (Js, Option<usize>) {
    let mut looked = 0;
    let last = answers.iter().enumerate().rev().find_map(|(index, answer)| {
        looked += 1;
        answer.as_ref().and_then(Option::as_ref).map(|answer| (index, answer))
    });
    answers_read(looked);
    (carried_of(op, last.map(|(_, answer)| answer), init), last.map(|(index, _)| index))
}

/// Whether an op's answer is read from its last member's answer alone
/// (`collection_answer`), so an earlier one need not be held.
fn answers_only_last(op: CollectionOp) -> bool {
    match op {
        CollectionOp::Reduce | CollectionOp::IndexFold | CollectionOp::ReduceRight | CollectionOp::Range | CollectionOp::FoldUntil => true,
        CollectionOp::Map
        | CollectionOp::Filter
        | CollectionOp::Groupby
        | CollectionOp::Keyby
        | CollectionOp::Sort
        | CollectionOp::IndexMap
        | CollectionOp::Map2
        | CollectionOp::MapFold
        | CollectionOp::Scan
        | CollectionOp::TakeWhile
        | CollectionOp::DropWhile
        | CollectionOp::SplitWhile
        | CollectionOp::Chunk
        | CollectionOp::FlatMap => false,
    }
}

fn carried_of(op: CollectionOp, last: Option<&Js>, init: &Js) -> Js {
    let Some(last) = last else { return init.clone() };
    match op {
        CollectionOp::MapFold => place(last, 0),
        CollectionOp::FoldUntil => field_of(last, "value"),
        _ => last.clone(),
    }
}

/// A list's member at `index`, or null.
fn place(value: &Js, index: usize) -> Js {
    match value {
        Js::Array(list) => list.items().get(index).cloned().unwrap_or(Js::Null),
        _ => Js::Null,
    }
}

/// A dict's value at `key`, or null.
fn field_of(value: &Js, key: &str) -> Js {
    match value {
        Js::Object(map) => map.get(key).cloned().unwrap_or(Js::Null),
        _ => Js::Null,
    }
}

/// Whether a member's answer stops an op that `CollectionOp::stops`: a
/// test that does not answer `true`, or `done: true`.
fn stops_at(op: CollectionOp, answer: &Js) -> bool {
    match op {
        CollectionOp::FoldUntil => matches!(field_of(answer, "done"), Js::Bool(true)),
        CollectionOp::TakeWhile | CollectionOp::DropWhile | CollectionOp::SplitWhile => !matches!(answer, Js::Bool(true)),
        _ => false,
    }
}

/// The members of the list an op reads. An op added from Gleam's `list`
/// reads an absent list as an empty one, as every list function does.
fn listed(op: CollectionOp, spelling: &str, value: &Js) -> Result<Vec<Js>, Stop> {
    match value {
        Js::Array(list) => Ok(list.items().clone()),
        _ if value.is_nullish() && op.added_name().is_some() => Ok(Vec::new()),
        // Nothing is what a read answers where the host holds no value
        // (a field the record leaves empty), which no save check sees;
        // a value of another type is one the check let through.
        _ => {
            let message = if value.is_nullish() {
                format!("'{spelling}' reads a collection of values and got nothing (the value it reads is empty)")
            } else {
                format!("'{spelling}' reads a collection of values and got {} — the checker should have caught this", value.type_of())
            };
            Err(Stop::Thrown(Failure::engine("MOVENG_RUNTIME", message)))
        }
    }
}

/// `Number.range`'s whole numbers from `from` towards `to`, `to` left out,
/// counted before they are built against the members one list may hold.
fn whole_numbers(spelling: &str, from: &Js, to: Option<&Js>, limit: usize) -> Result<Vec<Js>, Stop> {
    let failed = |error| Stop::Thrown(Failure::of_eval(error, spelling));
    let from = crate::list_builtins::whole(from, spelling, "from").map_err(failed)?;
    let to = crate::list_builtins::whole(to.unwrap_or(&Js::Null), spelling, "to").map_err(failed)?;
    let count = from.abs_diff(to);
    if count > limit as u64 {
        return Err(Stop::Thrown(Failure::Limit(crate::limits::LimitExceeded::built_list(spelling, u128::from(count), limit))));
    }
    let numbers: Vec<i64> = if from <= to { (from..to).collect() } else { ((to + 1)..=from).rev().collect() };
    Ok(numbers.into_iter().map(|n| Js::Number(n as f64)).collect())
}

/// `isMemberFailure`: the member's own failure, which `onError` may forgive;
/// the run's (its cost cap, the call depth, the call ceiling, its request limit, a lost lease)
/// passes through, and so does this engine's own refusal of a reading the
/// TypeScript's member would have made (forgiving it would drop a member the
/// TypeScript keeps).
pub(crate) fn is_member_failure(failure: &Failure) -> bool {
    let host = |error: &crate::executor::HostError| {
        !matches!(error.detail.get("name").and_then(serde_json::Value::as_str), Some("AdapterCallCeilingExceeded" | "RunRequestLimitExceeded" | "RunLeaseLost" | "RunCancelledSignal"))
    };
    match failure {
        Failure::Engine { class: crate::eval::ErrorClass::Unreproduced, .. } => false,
        Failure::Engine { .. } => true,
        Failure::Host(error) => host(error),
        // A refusal no handler took: the host's failure it wraps.
        Failure::Refused(refusal) => host(&refusal.host),
        Failure::Undeclared(_) => true,
        Failure::CapExceeded(_) | Failure::CallDepth { .. } | Failure::Limit(_) => false,
    }
}

/// Whether `new`, of the member (or arm) at `new_at`, is the failure an op
/// reports over `held`, of the one at `held_at`: a limit met outranks any
/// other failure, since nothing may forgive it and an ordinary failure
/// reported in its place could be; otherwise the earliest one's.
pub(crate) fn reported_over(new: &Stop, new_at: usize, held: &Stop, held_at: usize) -> bool {
    let limit = |stop: &Stop| matches!(stop, Stop::Thrown(Failure::Limit(_)));
    match (limit(new), limit(held)) {
        (true, false) => true,
        (false, true) => false,
        _ => new_at < held_at,
    }
}

/// `getErrorMessage(error)`: a `MovementEngineError`'s message carries its code.
pub(crate) fn error_message(failure: &Failure) -> String {
    match failure {
        Failure::Engine { class: crate::eval::ErrorClass::Engine(code), message } => format!("{code}: {message}"),
        Failure::Engine { class: crate::eval::ErrorClass::Unreproduced, .. } => unreachable!("never forgiven"),
        Failure::Engine { message, .. } => message.clone(),
        Failure::Host(error) => error.message().to_string(),
        Failure::Refused(refusal) => refusal.host.message().to_string(),
        Failure::Undeclared(refusal) => format!("{}: {}", crate::run::UNDECLARED_REFUSAL, refusal.undeclared_message()),
        Failure::CapExceeded(_) | Failure::CallDepth { .. } | Failure::Limit(_) => unreachable!("never forgiven"),
    }
}

#[cfg(test)]
mod spelling_tests {
    use super::*;
    use movement_parser::ast::{ArmExpression, ExprSlot, Loc, Span};
    use movement_parser::lowering::expression::SortCompare;

    fn op(op: CollectionOp, compare: Option<SortCompare>) -> CollectionOpExpression {
        let span = Span { start: Loc { line: 1, col: 1 }, end: Loc { line: 1, col: 2 } };
        let source = ExprSlot { raw: "rows".into(), span, eager: false };
        CollectionOpExpression { op, source, second: None, init: None, config: None, r#fn: ArmExpression::Ref { name: "key".into(), span }, compare, span }
    }

    /// A run-time refusal names the sort its author wrote.
    #[test]
    fn a_typed_sort_is_named_as_written() {
        assert_eq!(spelling(&op(CollectionOp::Sort, None)), "sort");
        assert_eq!(spelling(&op(CollectionOp::Map, None)), "MAP");
        for (compare, written) in [(SortCompare::Number, "Number.sort"), (SortCompare::Text, "Text.sort"), (SortCompare::Date, "Date.sort"), (SortCompare::Datetime, "DateTime.sort")] {
            assert_eq!(spelling(&op(CollectionOp::Sort, Some(compare))), written);
        }
    }
}

#[cfg(test)]
mod retired_tests {
    use crate::js::Js;
    use serde_json::json;

    /// A run of `body` whose program the host reports checked clean (an
    /// unchecked program: the check is the host's), on an arrival at
    /// `crm`'s `Company`: its `done`.
    fn unchecked(body: &str) -> serde_json::Value {
        let source = format!("import {{ crm }} from adapters\n\ncrm0 = connect crm\n\nfunction sync(c: <crm0-[:Company]->>) {{\n{body}}}\n\nlisten to crm0-[:Company]-> fire sync\n");
        let catalog = json!({ "adapters": { "crm": { "constructionArgs": [], "schemas": { "": {
            "positions": { "Company": { "properties": { "id": "text" }, "edges": {} } },
            "collections": { "Company": { "target": "Company" } },
            "writableRoots": {},
        } } } }, "credentials": {}, "plugins": {} });
        let landing = crate::env::object_of(vec![("recordId", Js::str("company-1")), ("recordType", Js::str("Company")), ("fields", crate::env::object_of(vec![("id", Js::str("company-1"))]))]);
        let arrival = crate::env::object_of(vec![("adapterType", Js::str("crm")), ("edge", Js::str("Company")), ("landing", landing)]);
        let event = crate::env::object_of(vec![("pipelineInputId", Js::str("p")), ("adapterType", Js::str("crm")), ("triggerType", Js::str("arrival")), ("arrival", arrival)]);
        let input = json!({
            "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
            "now": "2026-12-09T12:00:00.000Z", "movementName": "sync", "event": crate::env::encode_plain(&event), "catalog": catalog,
        });
        let serve = |request: &crate::executor::PendingRequest| match (request.family, request.method.as_str()) {
            ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
            ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "crm", "methods": ["describe"] } }),
            ("control.cancel", _) => json!({ "value": false }),
            ("trace", "append") | ("locks", "release") => json!({}),
            ("locks", "acquire") => json!({ "value": { "token": "k1" } }),
            other => panic!("unexpected {other:?}"),
        };
        let mut segment = crate::begin(&input.to_string()).unwrap();
        let mut step = segment.start().unwrap();
        let mut outstanding = std::collections::VecDeque::new();
        loop {
            match step {
                crate::executor::Step::Done(done) => return done,
                crate::executor::Step::Pending(pending) => {
                    outstanding.extend(pending);
                    let request = outstanding.pop_front().expect("a request to answer");
                    let answer = crate::read_answer(&serve(&request).to_string()).unwrap();
                    step = segment.answer(request.id, answer).unwrap();
                }
            }
        }
    }

    /// The retired `sort` by a function key (the tree's `SORTBY`, no typed
    /// compare) that reaches the engine unchecked is refused by name before
    /// its function runs once; the typed sort it is now runs to the end.
    #[test]
    fn the_retired_keyed_sort_is_refused_at_run_time() {
        let refused = unchecked("  ranked = sort([3, 1, 2], (x) => fail(\"the key ran\"))\n  return ranked\n");
        let text = refused.to_string();
        assert!(text.contains("`sort` is retired: the checker refuses it, so this program was not checked under this release (run `listen-fire check`)"), "{text}");
        assert!(!text.contains("the key ran"), "{text}");
        let ran = unchecked("  ranked = Number.sort([3, 1, 2], (x) => 0 - x)\n  return ranked\n").to_string();
        assert!(!ran.contains("retired"), "{ran}");
        assert!(ran.starts_with("{\"result\""), "{ran}");
    }
}

#[cfg(test)]
mod member_failure_tests {
    #[test]
    fn a_run_that_reached_its_request_limit_is_not_a_members_failure() {
        let host = |name: &str| crate::run::Failure::Host(crate::executor::HostError { detail: serde_json::json!({ "kind": "request_limit", "message": "m", "name": name }) });
        assert!(!super::is_member_failure(&host("RunRequestLimitExceeded")));
        assert!(super::is_member_failure(&host("RemoteTransportError")));
    }
}
