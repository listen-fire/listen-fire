//! The closures family: not yet ported. Its codes (PORT.md has where the
//! TypeScript raises each):
//!
//! - MOV_BLOCK_READ_BACK_RETIRED
//! - MOV_BLOCK_RETURNS_NOTHING
//! - MOV_CLOSURE_NOT_DATA
//! - MOV_COLLECTION_OP_ARITY
//! - MOV_COLLECTION_OP_CONFIG
//! - MOV_COLLECTION_OP_NOT_A_COLLECTION
//! - MOV_COLLECTION_OP_RETURNS_NOTHING
//! - MOV_COMBINATOR_ARMS_ARE_ARGUMENTS
//! - MOV_COMBINATOR_ARM_NOT_FUNCTION
//! - MOV_COMBINATOR_ARM_TAKES_NOTHING
//! - MOV_COMBINATOR_NO_AWAIT
//! - MOV_INLINE_BLOCK_RETIRED
//! - MOV_PARALLEL_RETIRED


use std::rc::Rc;
use movement_parser::ast::{
    ArmExpression, ClosureExpression, CollectionOp, CollectionOpExpression, CombinatorArms, CombinatorExpression, CombinatorKind, Handed, Loc, RValue,
    Span, Statement,
};
use movement_parser::lowering::expression::SortCompare;
use serde_json::json;

use crate::checker::Checker;
use crate::families::flow::EffectRow;
use crate::slots::is_bare_ident;
use crate::types::scope_env::SymbolTypes;
use crate::codes;
use crate::diagnostic::Diagnostic;
use crate::scope::{Resolution, ScopeId, Symbol, SymbolId, SymbolKind};
use crate::types::field::{CollectionOrder, Ty, collection_order_of, list_of};
use crate::types::position::{ClosureParam, PlaneType, ReturnShape};

/// Whether a body hands a value back: a `return` at its own level, in an
/// `if` arm or in a write's refusal handler (a block, a closure or a movement
/// inside it returns for itself).
pub fn body_returns(statements: &[Statement]) -> bool {
    statements.iter().any(|statement| match statement {
        Statement::Return(_) => true,
        Statement::If(s) => s.arms.iter().any(|arm| body_returns(&arm.body)) || s.else_arm.as_ref().is_some_and(|e| body_returns(&e.body)),
        Statement::Write(s) => handler_returns(&s.write),
        Statement::Assign(s) => matches!(&s.value, RValue::Write { write } if handler_returns(write)),
        _ => false,
    })
}

/// Where a function that returns a value on some path can end without one.
#[derive(Debug, Clone, Copy)]
pub enum EndsWithoutValue {
    /// An `if` holding a `return` that has a path past it.
    Branch(Span),
    /// The body's end, reached past every `return` some other way (a write's
    /// refusal handler that returns).
    End(Span),
}

/// `None` where the body never returns (its call returns nothing) or where
/// every path through it returns or fails.
pub fn ends_without_value(statements: &[Statement], body_end: Span) -> Option<EndsWithoutValue> {
    if !body_returns(statements) || crate::checker::terminates(statements) {
        return None;
    }
    let branch = statements.iter().find_map(|statement| match statement {
        Statement::If(_) if body_returns(std::slice::from_ref(statement)) && !crate::checker::leaves(statement, true) => Some(statement.span()),
        _ => None,
    });
    Some(branch.map_or(EndsWithoutValue::End(body_end), EndsWithoutValue::Branch))
}

fn handler_returns(write: &movement_parser::ast::WriteExpression) -> bool {
    write.refused.as_ref().is_some_and(|handler| body_returns(&handler.body))
}

fn kind_name(kind: CombinatorKind) -> &'static str {
    match kind {
        CombinatorKind::Race => "race",
        CombinatorKind::Parallel => "parallel",
        CombinatorKind::All => "all",
    }
}

fn op_spelling(op: &CollectionOpExpression) -> String {
    match op.op {
        CollectionOp::Map => "MAP".into(),
        CollectionOp::Filter => "FILTER".into(),
        CollectionOp::Reduce => "REDUCE".into(),
        CollectionOp::Groupby => "GROUPBY".into(),
        CollectionOp::Keyby => "KEYBY".into(),
        CollectionOp::Sort => sort_spelling(op.compare),
        added => added.added_name().map_or_else(String::new, movement_parser::surface::table::spell),
    }
}

/// Whether a closure written in place for `map` takes a second parameter,
/// optional or not: `map` never hands one, and nothing else calls the
/// closure, so it would always be absent (the position is `List.indexMap`'s).
/// A function by name may take an optional second parameter that its other
/// callers hand, as a plugin's options are, and is not held to this.
fn takes_position_from_map(kind: &str, takes: &std::ops::RangeInclusive<usize>) -> bool {
    kind == "MAP" && *takes.end() > 1
}

/// What an op hands its function, said as a message says it, and the
/// parameters to write for it.
fn handed_words(handed: &[Handed]) -> (&'static str, &'static str) {
    match handed {
        [Handed::Member] => ("one member at a time", "(member)"),
        [Handed::Carried, Handed::Member] => ("two things — the value carried so far and the next member", "(carried, member)"),
        [Handed::Member, Handed::Position] => ("two things — the member and its position", "(member, position)"),
        [Handed::Member, Handed::Second] => ("two things — a member of each list, at the same position", "(member, other)"),
        [Handed::Carried, Handed::Member, Handed::Position] => ("three things — the value carried so far, the next member and its position", "(carried, member, position)"),
        _ => ("its members", "(member)"),
    }
}

/// No spelling of the tree's `SORTBY`: it exists only as `sort`, and a
/// typed sort's (`SORTBY_NUMBER`) as `Number.sort`.
pub fn sort_spelling(compare: Option<SortCompare>) -> String {
    match compare {
        None => "sort".into(),
        Some(compare) => movement_parser::surface::table::spell(movement_parser::surface::table::typed_sort(compare).plain),
    }
}

/// A typed sort by a function key as its author wrote it, for a remedy to
/// rewrite: `None` where its list is not written in place.
fn written_sort(op: &CollectionOpExpression) -> Option<crate::families::members::WrittenSort<'_>> {
    use crate::families::members::{WrittenKey, WrittenSort};
    let list = op.source.raw.trim();
    if list.is_empty() {
        return None;
    }
    let key = match &op.r#fn {
        ArmExpression::Ref { name, .. } => WrittenKey::Named(name),
        ArmExpression::Closure { closure, .. } => {
            // One call is held as a call, with its text as an expression.
            let answers = match closure.body.as_slice() {
                [Statement::Return(movement_parser::ast::ReturnStatement { value: RValue::Expr { expr }, .. })] => Some(expr),
                [Statement::Return(movement_parser::ast::ReturnStatement { value: RValue::Call { call }, .. })] => call.expression.as_ref(),
                _ => None,
            };
            match (closure.params.as_slice(), answers) {
                ([param], Some(answers)) if param.type_.is_none() && closure.return_type.is_none() => WrittenKey::Closure { param: &param.name, answers: answers.raw.trim() },
                _ => WrittenKey::Other,
            }
        }
    };
    Some(WrittenSort { list, key, settings: op.config.as_ref().map(|c| c.raw.trim()) })
}

/// `shiftLoc`.
fn shift(loc: Loc, by: isize) -> Loc {
    Loc { line: loc.line, col: loc.col.saturating_add_signed(by) }
}

fn edit(start: Loc, end: Loc, text: &str) -> serde_json::Value {
    json!({ "span": Span { start, end }, "text": text })
}

/// What a collection op hands its function (`CollectionMembers`): each
/// member, REDUCE's starting value, and what each may hold beyond its type.
struct Members {
    /// What the op hands, in order (`CollectionOp::handed`).
    handed: &'static [Handed],
    element: Option<Ty>,
    element_may_hold: Option<Ty>,
    /// `List.map2`'s member of its second list.
    second: Option<Ty>,
    carried: Option<Ty>,
    carried_may_hold: Option<Ty>,
}

impl Members {
    /// The type of what the op hands its function as `handed`.
    fn of(&self, handed: Handed) -> Option<&Ty> {
        match handed {
            Handed::Carried => self.carried.as_ref(),
            Handed::Member => self.element.as_ref(),
            Handed::Position => Some(&Ty::Number),
            Handed::Second => self.second.as_ref(),
        }
    }
}

/// A combinator's answer (`checkCombinator`'s value): its type, what its
/// slots may hold beyond that type (`combinatorMayHold`).
#[derive(Debug, Clone, Default)]
pub struct Receipt {
    pub ty: Option<Ty>,
    pub may_hold: Option<Ty>,
}

/// `combinatorMayLeaveSlotsNull`: a race settles on its first arm; an `all`
/// whose `onError` lets a failed arm through leaves that slot empty.
fn combinator_may_leave_slots_null(combinator: &CombinatorExpression) -> bool {
    if combinator.kind == CombinatorKind::Race {
        return true;
    }
    let Some(settings) = &combinator.settings else { return false };
    let Ok(parsed) = crate::slots::expression_of_slot(settings) else { return false };
    crate::families::collection_config::on_error_lets_through(&parsed, crate::families::collection_config::ALL_SETTING_KEYS)
}

/// `receiptMayHold`: each slot as what its arm's returns may hold, or the
/// record it hands back, which the tuple cannot type.
fn receipt_may_hold(nullable: bool, slots: &[ReturnShape]) -> Ty {
    Ty::Tuple {
        of: slots
            .iter()
            .map(|slot| {
                if !slot.returns {
                    return Some(Ty::Absent);
                }
                let held = slot.may_hold.clone().or_else(|| slot_type(slot))?;
                Some(if nullable { crate::types::field::maybe_absent(held) } else { held })
            })
            .collect::<Vec<_>>()
            .into(),
        rest: None,
    }
}

/// What an arm's returns are typed as in its slot: its value, or the record
/// it hands back.
fn slot_type(slot: &ReturnShape) -> Option<Ty> {
    slot.plane.field.clone().or_else(|| match slot.plane.pos.as_deref() {
        Some(crate::types::position::Position::Closure(_)) | None => None,
        Some(position) => Some(Ty::record(Some(position.clone()))),
    })
}

fn arm_span(arm: &ArmExpression) -> Span {
    match arm {
        ArmExpression::Closure { span, .. } | ArmExpression::Ref { span, .. } => *span,
    }
}

impl Checker<'_> {
    /// `declareClosureSelf`: a closure bound to a name may call itself by
    /// that name; a parameter of the same name shadows it.
    pub fn declare_closure_self(&mut self, name: &str, closure: &ClosureExpression, body: ScopeId) -> Option<SymbolId> {
        if closure.params.iter().any(|p| p.name == name) {
            return None;
        }
        let mut symbol = Symbol::new(name, SymbolKind::Binding, closure.span);
        symbol.is_closure = true;
        let id = self.scopes.add_symbol(symbol);
        self.note_declared(id);
        self.scopes.declare(body, id);
        if closure.return_type.is_some() {
            self.function_returns.insert(id, true);
        } else {
            self.selves.undeclared.insert(id);
        }
        Some(id)
    }

    /// `noteUndeclaredSelfCall`: the first call through a closure's own name,
    /// when that closure declared nothing.
    pub fn note_self_call(&mut self, id: SymbolId, span: Span) {
        if self.selves.undeclared.contains(&id) {
            self.selves.first_call.entry(id).or_insert(span);
        }
    }

    /// A self-call whose value is used: whether it binds anything is known
    /// once the body has been walked.
    pub fn note_bound_self_call(&mut self, written: &str, span: Span, scope: ScopeId) {
        let callee = written.to_string();
        if let Resolution::Found(id) = self.scopes.resolve(scope, &callee)
            && self.selves.undeclared.contains(&id)
        {
            self.selves.bound_calls.entry(id).or_default().push((written.to_string(), span));
        }
    }

    /// The closure's body has been walked: a self-call needed the type being
    /// worked out, unless the body hands nothing back, when its bound
    /// self-calls bound nothing.
    pub fn close_closure_self(&mut self, id: SymbolId, returns_nothing: bool) {
        let name = self.scopes.symbol(id).name.clone();
        if let Some(span) = self.selves.first_call.get(&id).copied()
            && !returns_nothing
        {
            self.report(
                codes::RECURSIVE_RETURN_TYPE,
                recursive_return_type_message(&name, &[&name, &name], &format!("{name} = (…): <number> => …")),
                span,
            );
        }
        if returns_nothing {
            for (callee, span) in self.selves.bound_calls.get(&id).cloned().unwrap_or_default() {
                self.report_call_returns_nothing(&callee, span);
            }
        }
    }
}

/// The self-names of closures that declared no return type, and how they
/// were called while their bodies were walked.
#[derive(Default)]
pub struct Selves {
    pub undeclared: std::collections::HashSet<SymbolId>,
    pub first_call: std::collections::HashMap<SymbolId, Span>,
    pub bound_calls: std::collections::HashMap<SymbolId, Vec<(String, Span)>>,
}

/// `recursiveReturnTypeMessage`.
pub fn recursive_return_type_message(name: &str, chain: &[&str], example: &str) -> String {
    let around = if chain.len() <= 2 {
        "calls itself".to_string()
    } else {
        format!("calls itself through {}", chain[1..chain.len() - 1].iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", "))
    };
    format!(
        "'{name}' {around} ({}), so it declares what it returns, as TypeScript requires — what its body returns cannot be worked out from a body that needs its own answer. Write the type after the parameters: '{example}'",
        chain.join(" → ")
    )
}

impl Checker<'_> {
    /// A closure bound to a name: whether its body hands a value back.
    pub fn note_closure_returns(&mut self, name: &str, value: &RValue, scope: ScopeId) {
        let RValue::Closure { closure } = value else { return };
        if let Some(id) = self.scopes.scope(scope).symbols.get(name).copied() {
            let returns = closure.return_type.is_some() || (body_returns(&closure.body) && !self.concise_body_returns_nothing(closure, scope));
            self.function_returns.insert(id, returns);
            self.note_ends_without_value(id, &closure.body, closure.span);
        }
    }

    /// Where the function `id` can end without the value it returns
    /// elsewhere, if it can.
    pub fn note_ends_without_value(&mut self, id: SymbolId, body: &[Statement], span: Span) {
        let body_end = Span { start: span.end, end: span.end };
        match ends_without_value(body, body_end) {
            Some(ends) => self.function_ends_without_value.insert(id, ends),
            None => self.function_ends_without_value.remove(&id),
        };
    }

    /// `(k) => g(k)` where `g` returns nothing returns nothing, as
    /// TypeScript's `() => g()` is `void` when `g` is: its one call runs as a
    /// statement (`check_return`). A parameter of the callee's name is
    /// another value, read where the body is.
    fn concise_body_returns_nothing(&mut self, closure: &ClosureExpression, scope: ScopeId) -> bool {
        let [Statement::Return(statement)] = closure.body.as_slice() else { return false };
        if !statement.concise {
            return false;
        }
        let callee = match &statement.value {
            RValue::Call { call } => call.callee.to_string(),
            RValue::Construct { construct } => construct.callee.to_string(),
            _ => return false,
        };
        let head = callee.split('.').next().unwrap_or_default();
        if closure.params.iter().any(|param| param.name == head) {
            return false;
        }
        self.concise_call_returns_nothing(&statement.value, scope)
    }

    fn report_fixed(&mut self, code: &str, message: String, span: Span, edits: Vec<serde_json::Value>) {
        let mut diagnostic = Diagnostic::error(code, message, span);
        diagnostic.fix = Some(json!({ "edits": edits }));
        self.push(diagnostic);
    }

    /// `reportCombinatorForm`: `parallel` is retired, the arms are arguments
    /// and nothing awaits a combinator.
    pub fn report_combinator_form(&mut self, expr: &CombinatorExpression, awaited: Option<Span>) {
        let kind = kind_name(expr.kind);
        if expr.kind == CombinatorKind::Parallel {
            self.report_parallel_retired(expr, awaited.unwrap_or(expr.span));
            return;
        }
        if let CombinatorArms::Literal { span, .. } = &expr.arms {
            self.report_fixed(
                codes::COMBINATOR_ARMS_ARE_ARGUMENTS,
                format!("'{kind}' takes its functions as arguments, not in a list — a closure is not data, so there is no list of them to pass. Write '{kind}(f, g)'"),
                *span,
                vec![edit(span.start, shift(span.start, 1), ""), edit(shift(span.end, -1), span.end, "")],
            );
        }
        if let Some(awaited) = awaited {
            self.report_fixed(
                codes::COMBINATOR_NO_AWAIT,
                format!("'await' marks where the run itself parks — a sleep, an until, an answer read — and '{kind}(…)' does not park by itself: its arms may, and the run parks where they do. Write '{kind}(…)' without 'await'"),
                awaited,
                vec![edit(awaited.start, expr.span.start, "")],
            );
        }
        if let Some(settings) = &expr.settings {
            if expr.kind == CombinatorKind::Race {
                self.report(
                    codes::COLLECTION_OP_CONFIG,
                    "'race' takes no settings — it settles on the first arm to finish, so every arm runs at once. 'all' takes { concurrency, onError }",
                    settings.span,
                );
            } else {
                self.check_collection_config(settings, kind, Some(crate::families::collection_config::ALL_SETTING_KEYS));
            }
        }
    }

    /// `reportInlineBlockRetired`: `{ … }.name` read a block's inner binding.
    pub fn report_inline_block_retired(&mut self, inline: &movement_parser::ast::InlineBlockExpression) {
        let binding = &inline.binding;
        self.report(
            codes::INLINE_BLOCK_RETIRED,
            format!("reading a block's inner binding by name ('{{ … }}.{binding}') is retired — a body hands its value back with 'return'. Bind the value directly, or write a closure ('() => {{ … return {binding} }}') where the body should run later."),
            inline.span,
        );
    }

    /// `reportBlockReadBack`: `orgs.name` reached into the block `orgs` was
    /// bound to for a name bound inside it — matched against what escaped.
    pub fn report_block_read_back(&mut self, names: &crate::slots::CollectedNames, scope: ScopeId, span: Span) {
        for (root, members) in &names.rooted {
            for member in members {
                let escaped = self.scopes.chain(scope).find_map(|s| self.scopes.scope(s).escaped.get(member).cloned());
                if escaped.flatten().as_deref() != Some(root.as_str()) {
                    continue;
                }
                self.report(
                    codes::BLOCK_READ_BACK_RETIRED,
                    format!("'{member}' is bound INSIDE the block '{root}' came from, and a block's bindings do not escape it — return the value from the block instead: '{root} = … {{ … return {member} }}'"),
                    span,
                );
                return;
            }
        }
    }

    /// `reportParallelRetired`.
    fn report_parallel_retired(&mut self, expr: &CombinatorExpression, written: Span) {
        let message = "'parallel' is retired — 'all' is the same join, its functions passed as arguments: every one runs, and the answer is what each returned, in their order";
        let no_await = "no 'await': 'all' does not park by itself, and an arm that waits parks the run";
        match &expr.arms {
            CombinatorArms::Dynamic { .. } => self.report(
                codes::PARALLEL_RETIRED,
                format!("{message}. Write 'all(f, g, …)', naming each function — a closure is not data, so there is no list of them to pass — and {no_await}"),
                written,
            ),
            CombinatorArms::Literal { span, .. } => self.report_fixed(
                codes::PARALLEL_RETIRED,
                format!("{message}. Write 'all(…)' — {no_await}"),
                written,
                vec![edit(written.start, shift(span.start, 1), "all("), edit(shift(span.end, -1), expr.span.end, ")")],
            ),
            CombinatorArms::Arguments { .. } => self.report_fixed(
                codes::PARALLEL_RETIRED,
                format!("{message}. Write 'all(…)' — {no_await}"),
                written,
                vec![edit(written.start, shift(expr.span.start, "parallel".len() as isize), "all")],
            ),
        }
    }

    /// `checkCombinator`: the arms are functions the combinator calls, so it
    /// parks, and its answer is positional — one slot per arm written down,
    /// each what that arm returned (`T | null` where a slot may be left
    /// empty: a race, or an `onError` that lets a failed arm through). Arms
    /// built at run time give an answer nobody can type.
    pub fn check_combinator(&mut self, combinator: &CombinatorExpression, scope: ScopeId) -> Receipt {
        let kind = kind_name(combinator.kind);
        // Running arms concurrently is still running them: the combinator
        // waits, so it parks.
        self.flag_suspend();
        let recorded = self.record_node(combinator.span, scope, crate::story::What::Combinator { combinator: combinator.kind, binding: None, arms: Vec::new() });
        let arms = match &combinator.arms {
            CombinatorArms::Literal { arms, .. } | CombinatorArms::Arguments { arms, .. } => arms,
            CombinatorArms::Dynamic { expr, .. } => {
                // A name bound to a list of functions written down, or to a
                // MAP that builds them from a closure, is as known as a literal
                // arm list: what each arm returns is what the receipt may hold.
                // Arms known only at run time stay untyped.
                let parsed = self.check_expr_slot_with(expr, scope, crate::checker::SlotOptions::default()).expr;
                let raw = expr.raw.trim();
                let arm_name = if is_bare_ident(raw) { Some(raw) } else { parsed.as_ref().and_then(crate::types::narrowing::bare_name) };
                let types = match arm_name.map(|name| self.scopes.resolve(scope, name)) {
                    Some(Resolution::Found(id)) => Some(self.scopes.symbol(id).types.clone()),
                    _ => None,
                };
                let nullable = combinator_may_leave_slots_null(combinator);
                let may_hold = match types {
                    Some(SymbolTypes { arm_returns: Some(arms), .. }) => Some(receipt_may_hold(nullable, &arms)),
                    Some(SymbolTypes { arms_each_return: Some(each), .. }) => match receipt_may_hold(nullable, std::slice::from_ref(&each)) {
                        Ty::Tuple { of, .. } => match of.first().cloned().flatten() {
                            Some(Ty::Absent) | None => None,
                            Some(slot) => Some(list_of(slot, crate::types::field::CollectionOrder::Unknown)),
                        },
                        _ => None,
                    },
                    _ => None,
                };
                return Receipt { may_hold, ..Receipt::default() };
            }
        };
        let nullable = combinator_may_leave_slots_null(combinator);
        // A race's arms are told apart by the race, so an await inside one
        // can learn whether a sibling sleeps.
        let race = (combinator.kind == CombinatorKind::Race).then(|| self.open_race());
        let before = self.effect_row();
        let checked: Vec<(ReturnShape, EffectRow)> = arms
            .iter()
            .enumerate()
            .map(|(index, arm)| match race {
                Some(race) => self.in_race_arm(race, index, |this| this.check_arm(arm, kind, scope)),
                None => self.check_arm(arm, kind, scope),
            })
            .collect();
        if let Some(race) = race {
            let rows: Vec<EffectRow> = checked.iter().map(|(_, row)| *row).collect();
            self.close_race(race, before, &rows);
        }
        let slots: Vec<ReturnShape> = checked.into_iter().map(|(slot, _)| slot).collect();
        if let Some(at) = recorded {
            self.record_arms(at, arms);
        }
        // A closure is not data: an arm that hands one back would keep it in
        // the answer.
        for (arm, slot) in arms.iter().zip(&slots) {
            let closure = matches!(slot.plane.pos.as_deref(), Some(crate::types::position::Position::Closure(_)))
                || crate::types::field::may_be_closure(slot.plane.field.as_ref())
                || crate::types::field::may_be_closure(slot.may_hold.as_ref());
            if slot.returns && closure {
                self.report(
                    codes::CLOSURE_NOT_DATA,
                    crate::types::field::closure_not_data_message(&format!("'{kind}' keeps what each arm returns in its answer, and this arm returns")),
                    arm_span(arm),
                );
            }
        }
        let may_hold = receipt_may_hold(nullable, &slots);
        let ty = Ty::Tuple {
            of: slots
                .iter()
                .map(|slot| {
                    // An arm that hands nothing back is an always-null slot under
                    // every combinator: a join cannot invent a value the arm never made.
                    if !slot.returns {
                        return Some(Ty::Absent);
                    }
                    let field = slot_type(slot)?;
                    Some(if nullable { crate::types::field::maybe_absent(field) } else { field })
                })
                .collect::<Vec<_>>()
                .into(),
            rest: None,
        };
        Receipt { ty: Some(ty), may_hold: Some(may_hold) }
    }

    /// `checkArm`: a closure written in place, or the name of a function; the
    /// combinator calls it with nothing, and what it returns is its slot.
    /// With what calling it may do.
    fn check_arm(&mut self, arm: &ArmExpression, kind: &str, scope: ScopeId) -> (ReturnShape, EffectRow) {
        match arm {
            ArmExpression::Closure { closure, span } => {
                let (body, row) = self.check_closure_walked(closure, scope, None, &format!("an arm of '{kind}'"), 0);
                let arity = crate::types::position::written_arity(&closure.params);
                if !arity.contains(&0) {
                    self.report_arm_arity(kind, &[], &arity, closure.params.first().map(|p| p.name.as_str()), *span);
                }
                self.absorb(row);
                (self.closure_returns(closure, body.value, scope), row)
            }
            ArmExpression::Ref { name, span } => {
                let (_, row) = self.check_named_arm(name, *span, kind, scope, &[]);
                (self.named_function_return(name, scope), row)
            }
        }
    }

    /// An arm or an op's function given by name: whether it hands a value
    /// back, where known, and what calling it may do.
    fn check_named_arm(&mut self, written: &str, span: Span, kind: &str, scope: ScopeId, handed: &[Handed]) -> (Option<bool>, EffectRow) {
        let expected = handed.len();
        let refused = |arity: &std::ops::RangeInclusive<usize>| !arity.contains(&expected);
        let callee = written.to_string();
        self.record_callable_named(&callee, span, scope);
        let id = match self.resolve_named_function(&callee, scope) {
            Resolution::Found(id) => id,
            failure => {
                self.report_resolution_failure(&callee, span, failure);
                return (None, EffectRow::default());
            }
        };
        let symbol = self.scopes.symbol(id).clone();
        if symbol.kind == SymbolKind::Movement {
            if let Some(holder) = self.holder_of(id) {
                self.note_hang_call(holder, span, format!("{written}(…)"));
            }
            self.call_movement(id);
            if let Some((arity, first)) = self.listens.movement_info(id).map(|info| (crate::types::position::written_arity(&info.params), info.params.first().map(|p| p.name.clone())))
                && refused(&arity)
            {
                self.report_arm_arity(kind, handed, &arity, first.as_deref(), span);
            }
            return (self.function_returns.get(&id).copied(), self.movement_row(id));
        }
        if symbol.kind == SymbolKind::Plugin
            && let Some(plugin) = self.function_as_value(id)
        {
            // A plugin's body is its module's: what it does is what it declares.
            let declared = match &plugin.origin {
                crate::types::position::ClosureOrigin::Plugin { effects: Some(effects), .. } => effects.suspend == Some(true),
                _ => false,
            };
            let row = EffectRow { suspends: declared, ..EffectRow::default() };
            self.absorb(row);
            if !plugin.arity().contains(&expected) {
                self.report_arm_arity(kind, handed, &plugin.arity(), plugin.params.first().map(|p| p.name.as_str()), span);
            }
            return (Some(plugin.returns.returns), row);
        }
        if let Some(crate::types::position::Position::Closure(closure)) = &symbol.types.pos {
            if let Some(holder) = self.holder_of(id) {
                self.note_hang_call(holder, span, format!("{written}(…)"));
            }
            let row = self.closure_row(id);
            self.absorb(row);
            if refused(&closure.arity()) {
                self.report_arm_arity(kind, handed, &closure.arity(), closure.params.first().map(|p| p.name.as_str()), span);
            }
            return (self.function_returns.get(&id).copied(), row);
        }
        if symbol.kind == SymbolKind::FileImport || symbol.is_closure {
            return (None, EffectRow::default());
        }
        self.report(
            codes::COMBINATOR_ARM_NOT_FUNCTION,
            format!("'{written}' is {}, and '{kind}' RUNS its arms — an arm has to be a function. Name a movement, or write the work as a closure: `() => {{ … }}`.", symbol.kind.describe()),
            span,
        );
        (None, EffectRow::default())
    }

    /// `reportArmArity`. `expected` is what the op hands its function; none
    /// for a combinator's arm.
    fn report_arm_arity(&mut self, kind: &str, expected: &[Handed], takes: &std::ops::RangeInclusive<usize>, param: Option<&str>, span: Span) {
        let got = crate::families::calls::spell_count(takes);
        if expected.is_empty() {
            let which = param.map_or_else(|| "a parameter".to_string(), |p| format!("'{p}'"));
            self.report(
                codes::COMBINATOR_ARM_TAKES_NOTHING,
                format!("'{kind}' calls its arms with nothing, so {which} could only ever arrive null. Take no parameters — a closure already sees everything in scope where it is written."),
                span,
            );
            return;
        }
        let (what, write) = handed_words(expected);
        self.report(codes::COLLECTION_OP_ARITY, format!("'{kind}' calls its function with {what}, and this one takes {got}: write '{write} => {{ … }}'"), span);
    }

    /// `checkCollectionOp`: the slots, the function the op is given, and
    /// the op's value — what the function hands back, collected as the op
    /// collects it.
    pub fn check_collection_op(&mut self, op: &CollectionOpExpression, scope: ScopeId, written: Option<&crate::families::calls::WrittenCall>) -> ReturnShape {
        self.check_collection_op_arms(op, scope, written).0
    }

    /// `checkCollectionOp`, and — for a `MAP` whose function hands back
    /// functions — what each of those returns (`collectionArmsReturn`).
    /// `written`: the call as its author wrote it, where it is written in
    /// place (an op read off the wire is not).
    pub fn check_collection_op_arms(&mut self, op: &CollectionOpExpression, scope: ScopeId, written: Option<&crate::families::calls::WrittenCall>) -> (ReturnShape, Option<ReturnShape>) {
        let spelling = &op_spelling(op);
        let source = self.check_expr_slot_with(&op.source, scope, crate::checker::SlotOptions::default());
        let init = op.init.as_ref().map(|init| self.check_expr_slot_with(init, scope, crate::checker::SlotOptions::default()));
        // A retired sort is refused as retired alone (`respell_keyed_sort`):
        // its settings are judged once it is renamed.
        let retired_sort = op.op == CollectionOp::Sort && op.compare.is_none();
        if let Some(config) = op.config.as_ref().filter(|_| !retired_sort) {
            if op.op == CollectionOp::Sort {
                self.check_sort_settings(config, spelling);
            } else {
                self.check_collection_config(config, spelling, None);
            }
        }
        let second = op.second.as_ref().map(|second| self.check_expr_slot_with(second, scope, crate::checker::SlotOptions::default()));
        // `Number.range` runs over the whole numbers between two numbers.
        let element = if op.op == CollectionOp::Range {
            for (slot, ty) in [(Some(&op.source), source.ty.as_ref()), (op.second.as_ref(), second.as_ref().and_then(|s| s.ty.as_ref()))] {
                if let (Some(slot), Some(ty)) = (slot, ty)
                    && !matches!(ty, Ty::Number | Ty::Never)
                {
                    self.report(codes::BUILTIN_ARG_TYPE, format!("'{spelling}' counts between two numbers, and this is `{}`", crate::types::field::spell_type(ty)), slot.span);
                }
            }
            Some(Ty::Number)
        } else {
            self.collection_element(&op.source, source.expr.as_ref(), source.ty.as_ref(), spelling, scope)
        };
        let second_element = match (&op.second, &second) {
            (Some(slot), Some(checked)) if op.op == CollectionOp::Map2 => self.collection_element(slot, checked.expr.as_ref(), checked.ty.as_ref(), spelling, scope),
            _ => None,
        };
        let ordering = if op.op == CollectionOp::Range { CollectionOrder::Ordered } else { collection_order_of(source.ty.as_ref()) };
        // The ops that read members by position, held to the rule every
        // order-sensitive fold is; `List.flatMap` answers each member alone.
        if !matches!(op.op, CollectionOp::Map | CollectionOp::Filter | CollectionOp::Groupby | CollectionOp::Keyby | CollectionOp::Sort | CollectionOp::FlatMap | CollectionOp::Range) {
            let mut lists = vec![(&op.source, ordering)];
            if let (Some(slot), Some(checked)) = (&op.second, &second) {
                lists.push((slot, collection_order_of(checked.ty.as_ref())));
            }
            for (slot, order) in lists {
                if order != CollectionOrder::Unordered {
                    continue;
                }
                let message = if op.op == CollectionOp::Reduce {
                    "'REDUCE' reads the members one after another, so the answer depends on the order they are in — and nothing has given this collection one. Order the traversal it came from ('ORDER BY'), or fold it with something that answers the same over any order ('COUNT', 'NUMBER.SUM', 'NUMBER.SMALLEST', 'NUMBER.LARGEST', 'ONLY').".to_string()
                } else {
                    format!("{spelling} reads a list by the place of its members, and this collection comes back in no particular order — the same line would give different members run to run. Order the traversal it came from, or sort the list first (`Number.sort(list)`, `Text.sort(list)`).")
                };
                self.report(codes::FOLD_NEEDS_ORDER, message, slot.span);
            }
        }
        let handed = op.op.handed();
        let element_may_hold = source.may_hold.as_ref().and_then(crate::types::field::collection_element_of);
        // `reduce` with no start starts from the first member.
        let (carried, carried_may_hold) = match &init {
            Some(init) => (init.ty.clone(), init.may_hold.clone()),
            None if op.op.carries() => (element.clone(), element_may_hold.clone()),
            None => (None, None),
        };
        let members = Members { handed, element: element.clone(), element_may_hold, second: second_element, carried, carried_may_hold };
        let carried = members.carried.clone();
        let arity = handed.len();
        // The function is called once per member, so a parameter it leaves
        // untyped takes the type of what the op hands it there.
        let as_value = |ty: Option<Ty>| PlaneType { field: ty, pos: None };
        let supplied: Vec<PlaneType> = handed.iter().map(|h| as_value(members.of(*h).cloned())).collect();
        // `kept_present`: a FILTER's closure keeps only members that are there (`keepsPresent`).
        let (returns, shape, kept_present) = match &op.r#fn {
            ArmExpression::Closure { closure, span } => {
                let takes = crate::types::position::written_arity(&closure.params);
                if takes_position_from_map(spelling, &takes) {
                    self.report(
                        codes::COLLECTION_OP_ARITY,
                        format!("'{spelling}' calls its function with one member at a time, and never with its position, so a second parameter could only ever arrive absent. For each member with its position, write `List.indexMap(xs, (x, i) => …)`"),
                        *span,
                    );
                } else if !takes.contains(&arity) {
                    self.report_arm_arity(spelling, handed, &takes, closure.params.first().map(|p| p.name.as_str()), *span);
                }
                let keeps = if op.op == CollectionOp::Filter { closure.params.first().map(|p| p.name.as_str()) } else { None };
                let given = crate::checker::Supplied { count: arity, types: &supplied, keeps };
                let (returned, row) = self.check_closure_supplied(closure, scope, None, &format!("the function for '{spelling}'"), given);

                // A parameter left untyped takes the member's type.
                let of = crate::binding_types::ParamOf::closure(closure, None);
                let bound: Vec<(ClosureParam, bool)> = closure
                    .params
                    .iter()
                    .enumerate()
                    .map(|(index, param)| match &param.type_ {
                        Some(written) => (ClosureParam::of(param, self.declared_param_plane(&of, param, written, scope)), true),
                        None => (ClosureParam::of(param, supplied.get(index).cloned().unwrap_or_else(|| crate::checker::never_handed(param))), false),
                    })
                    .collect();
                let callee = format!("the function for '{spelling}'");
                self.check_members_fields_in_hand(spelling, &callee, &bound, &members, *span);
                self.check_members_fit_params(op, spelling, (&callee, None), &bound, &members);
                self.absorb(row);
                let returns = Some(!returned.returns.is_empty() || closure.return_type.is_some());
                (returns, self.closure_returns(closure, returned.value, scope), returned.kept_present)
            }
            ArmExpression::Ref { name, span } => {
                let (returns, _) = self.check_named_arm(name, *span, spelling, scope, handed);
                let named: Vec<(ClosureParam, bool)> = self.named_function_params(name, scope).into_iter().map(|param| (param, true)).collect();
                let callee = format!("'{name}'");
                let wire = self.named_function_crosses_to_a_module(name, scope);
                self.check_members_fields_in_hand(spelling, &callee, &named, &members, *span);
                self.check_members_fit_params(op, spelling, (&callee, wire.then_some(name.as_str())), &named, &members);
                (returns, self.named_function_return(name, scope), false)
            }
        };
        if op.op != CollectionOp::Map && returns == Some(false) {
            self.report(
                codes::COLLECTION_OP_RETURNS_NOTHING,
                format!("the function for '{spelling}' hands nothing back, so there is nothing for '{spelling}' to do with each member — 'return' the answer for one."),
                arm_span(&op.r#fn),
            );
        }
        // A MAP function with no `return` leaves each slot absent.
        let shape = if op.op == CollectionOp::Map && !shape.returns { ReturnShape { returns: true, plane: as_value(Some(Ty::Absent)), may_hold: None } } else { shape };
        let returned = shape.plane.field.clone().or_else(|| shape.plane.pos.as_deref().map(|p| Ty::record(Some(p.clone()))));
        // A closure is not data: an op never files closures as its answer
        // — a MAP's members, a GROUPBY's groups or a KEYBY's values.
        use crate::types::field::{closure_not_data_message, may_be_closure};
        let returns_closure = shape.plane.pos.as_deref().is_some_and(crate::types::position::Position::is_closure) || may_be_closure(returned.as_ref()) || may_be_closure(shape.may_hold.as_ref());
        if matches!(op.op, CollectionOp::Map | CollectionOp::IndexMap | CollectionOp::Map2 | CollectionOp::Scan) && returns_closure {
            self.report(
                codes::CLOSURE_NOT_DATA,
                closure_not_data_message(&format!("'{spelling}' answers a list of what its function returns, and its function returns")),
                op.span,
            );
        }
        if matches!(op.op, CollectionOp::Groupby | CollectionOp::Keyby) && may_be_closure(element.as_ref()) {
            self.report(codes::CLOSURE_NOT_DATA, closure_not_data_message(&format!("'{spelling}' files each member under a key, and each member is")), op.source.span);
        }
        if retired_sort {
            self.respell_keyed_sort(op, returned.as_ref(), written);
        } else if op.op == CollectionOp::Sort {
            self.check_sort_by(op, source.expr.as_ref(), element.as_ref(), returned.as_ref());
        }
        if matches!(op.op, CollectionOp::Groupby | CollectionOp::Keyby) {
            let diagnostics = {
                let env = self.typing_env(scope);
                let mut typing = crate::types::Typing::new(&env, arm_span(&op.r#fn));
                crate::families::values::require_dict_key(&mut typing, returned.as_ref(), &format!("filed under by '{spelling}'"));
                typing.diagnostics
            };
            for diagnostic in diagnostics {
                self.push(diagnostic);
            }
            // The run refuses a member whose key answers nothing, so a key
            // that may is refused here, as TypeScript refuses `string |
            // undefined` where an object key is needed (a warning in 0.14).
            if matches!(returned, Some(Ty::MaybeAbsent(_) | Ty::Absent)) {
                self.push(crate::diagnostic::Diagnostic::error(
                    codes::DICT_KEY_MAY_BE_ABSENT,
                    format!("'{spelling}' files each member under its key, and this key may answer nothing, which fails the run when it does. Give it a fallback: `… ?? \"none\"`."),
                    arm_span(&op.r#fn),
                ));
            }
        }
        if op.op == CollectionOp::Chunk {
            let diagnostics = {
                let env = self.typing_env(scope);
                let mut typing = crate::types::Typing::new(&env, arm_span(&op.r#fn));
                crate::families::values::require_transparent(&mut typing, returned.as_ref(), &format!("the key '{spelling}' compares with `==`, which compares plain values"));
                typing.diagnostics
            };
            for diagnostic in diagnostics {
                self.push(diagnostic);
            }
        }
        let ordered = |of: Ty| list_of(of, CollectionOrder::Ordered);
        let value = match op.op {
            CollectionOp::Map => returned.map(|r| list_of(r, ordering)),
            // Present, where the function's own test keeps only members that
            // are there (TypeScript's inferred type predicate).
            CollectionOp::Filter => element.map(|e| list_of(if kept_present { crate::types::field::strip_absent(&e).clone() } else { e }, ordering)),
            // With no start, an empty list answers absent.
            CollectionOp::Reduce if op.init.is_none() => returned.or(carried).map(crate::types::field::maybe_absent),
            CollectionOp::Reduce | CollectionOp::IndexFold | CollectionOp::ReduceRight | CollectionOp::Range => returned.or(carried),
            CollectionOp::IndexMap | CollectionOp::Map2 => returned.map(ordered),
            CollectionOp::FlatMap => returned.as_ref().and_then(crate::types::field::collection_element_of).map(|of| list_of(of, ordering)),
            CollectionOp::Scan => returned.or(carried).map(ordered),
            // `[carried, y]` from each member: the last carried value, and every `y`.
            CollectionOp::MapFold => {
                let (last, each) = returned.as_ref().and_then(crate::types::list_functions::pair_slots).unwrap_or((None, None));
                Some(Ty::Tuple { of: Rc::new(vec![last.or(carried), each.map(ordered)]), rest: None })
            }
            // `{ value, done }` from each member: the value it stopped at.
            CollectionOp::FoldUntil => match returned.as_ref().map(crate::types::field::strip_absent) {
                Some(Ty::Dict { shape: Some(shape), .. }) => shape.0.get("value").cloned().flatten().or(carried),
                _ => carried,
            },
            CollectionOp::TakeWhile | CollectionOp::DropWhile => element.map(ordered),
            CollectionOp::SplitWhile => element.map(|e| {
                let part = ordered(e);
                Ty::Tuple { of: Rc::new(vec![Some(part.clone()), Some(part)]), rest: None }
            }),
            CollectionOp::Chunk => element.map(|e| ordered(ordered(e))),
            CollectionOp::Groupby => element.map(|e| Ty::Dict { of: Rc::new(list_of(e, ordering)), shape: None }),
            CollectionOp::Keyby => element.map(|e| Ty::Dict { of: Rc::new(e), shape: None }),
            // The members themselves, now in an order.
            CollectionOp::Sort => element.map(|e| list_of(e, CollectionOrder::Ordered)),
        };
        // What the function's returns may hold beyond that type travels with
        // the op's value, as a call's does: MAP's as members, REDUCE's as itself.
        let arms_each_return = match shape.plane.pos.as_deref() {
            Some(crate::types::position::Position::Closure(closure)) if op.op == CollectionOp::Map => Some(closure.returns.clone()),
            _ => None,
        };
        let may_hold = match op.op {
            CollectionOp::Map => shape.may_hold.map(|held| list_of(held, ordering)),
            CollectionOp::IndexMap | CollectionOp::Map2 => shape.may_hold.map(|held| list_of(held, CollectionOrder::Ordered)),
            CollectionOp::Reduce | CollectionOp::IndexFold | CollectionOp::ReduceRight | CollectionOp::Range => shape.may_hold,
            _ => None,
        };
        (ReturnShape { returns: true, plane: as_value(value), may_hold }, arms_each_return)
    }

    /// The parameters of a function named as an op's function, with the
    /// types they are written with.
    /// `checkSortBy`: `sort` by a function key is refused where `SORT(xs,
    /// key)` was, the key being the function: a walk written inside the
    /// call, or a key read off members that are plain values. Past those,
    /// what the function answers for each member is what the members are
    /// ranked by, so it is one value with an order; a typed sort's
    /// (`Number.sort`) is one of its type, as the member rule holds a plain
    /// sort's members (an absent one goes last).
    fn check_sort_by(&mut self, op: &CollectionOpExpression, walk: Option<&movement_parser::lowering::expression::Expression>, element: Option<&Ty>, key: Option<&Ty>) {
        use crate::families::values::{is_bare_walk, is_plain_value};
        let span = arm_span(&op.r#fn);
        let sort = sort_spelling(op.compare);
        if walk.is_some_and(is_bare_walk) {
            self.report(
                codes::SORT_KEY_ON_WALK,
                format!("{sort} reads a key off each record, and a walk written inside the call hands its records over without the graph they came from. Bind the walk first — `entries = … {{ return … }}` — then sort the name."),
                op.source.span,
            );
            return;
        }
        let within = |d: &crate::diagnostic::Diagnostic| {
            (d.span.start.line, d.span.start.col) >= (span.start.line, span.start.col) && (d.span.end.line, d.span.end.col) <= (span.end.line, span.end.col)
        };
        if element.is_some_and(is_plain_value) && key_reads_off_member(&op.r#fn) {
            // This says it of the key; the read's own refusal (a field off
            // text) would say it twice.
            self.diagnostics.retain(|d| d.code != codes::TEXT_HAS_NO_FIELDS || !within(d));
            self.report(
                codes::SORT_KEY_ON_SCALAR,
                format!("{sort} reads this key off each member, and these members are plain values — there is nothing to read it from. Order them by themselves: `{sort}(…)` or `{sort}(…, {{ order: \"desc\" }})`."),
                span,
            );
            return;
        }
        let Some(key) = key else {
            // A typed sort cannot rank by what the checker cannot type,
            // unless the key's own expression was refused already (an
            // unknown field or name): its error is the one to fix.
            use crate::families::members::{MemberKind, Members};
            let kind = if key_answers_null(&op.r#fn) { MemberKind::Nothing } else { MemberKind::Untyped };
            // Nor when the list it sorts was refused: the members are then
            // unknown because of that error.
            let source = op.source.span;
            let source_refused = element.is_none() && self.diagnostics.iter().any(|d| d.is_error() && (d.span.start.line, d.span.start.col) >= (source.start.line, source.start.col) && (d.span.end.line, d.span.end.col) <= (source.end.line, source.end.col));
            if let Some(compare) = op.compare
                && !source_refused
                && !self.diagnostics.iter().any(|d| d.is_error() && within(d))
            {
                self.refuse_sort_key(op, compare, &Members { kind, may_be_absent: false });
            }
            return;
        };
        if crate::families::values::is_keyed_value(key) {
            let what = if crate::types::field::records_alone(Some(key)).is_some() { "a record" } else { "a value with named parts" };
            self.report(
                codes::SORT_NEEDS_KEY,
                format!("{sort} ranks the members by what its function answers, and it answers {what}, which has no order of its own — answer one of its fields: `{sort}(xs, (x) => x.`Added At`)`."),
                span,
            );
            return;
        }
        if crate::types::field::collection_element_of(key).is_some() {
            self.report(
                codes::ORDER_KEY_MULTI,
                format!("{sort} needs one value per member to rank it by, and this function answers with several. Fold them to one (Number.smallest(…), Number.largest(…), first(…)), or answer a single-valued field."),
                span,
            );
            return;
        }
        let Some(compare) = op.compare else { return };
        self.refuse_sort_key(op, compare, &crate::families::members::member_of(key));
    }

    /// The retired `sort` by a function key, respelled from what its
    /// function answers through the table of what replaces it (`RETIREMENTS`,
    /// `typed_spelling::retired_by_key`): where it is written `sort`, its
    /// callee renamed; where written otherwise (`SORTBY(rows, settings, f)`),
    /// the whole call as the typed sort takes it. `written` is the call as
    /// the tree holds it, where it is written in place. Taken by the
    /// parser's finding at the call.
    fn respell_keyed_sort(&mut self, op: &CollectionOpExpression, key: Option<&Ty>, written: Option<&crate::families::calls::WrittenCall>) {
        use crate::families::members::{MemberKind, Members};
        use crate::families::typed_spelling::Rewrite;
        let table = movement_parser::surface::table::by_canonical(movement_parser::surface::table::SORT_BY);
        let Some((retirement, current)) = movement_parser::surface::table::retirement(movement_parser::surface::table::SORT_BY).zip(table.map(|row| row.current)) else { return };
        let answers = match key {
            Some(key) => crate::families::members::member_of(key),
            None => Members { kind: if key_answers_null(&op.r#fn) { MemberKind::Nothing } else { MemberKind::Untyped }, may_be_absent: false },
        };
        let written_sort = written_sort(op);
        let rewrite = |now: &str| match written {
            Some(w) if w.callee == current => Rewrite::Callee(now.to_string()),
            Some(_) => written_sort.as_ref().and_then(|s| s.by(now)).map_or(Rewrite::Unwritten, Rewrite::Whole),
            None => Rewrite::Unwritten,
        };
        let callee = written.map_or(current, |w| w.callee.as_str());
        let (message, fix) = crate::families::typed_spelling::retired_by_key(retirement, &answers, callee, crate::families::typed_spelling::KeyWritten::Function, rewrite, written_sort.as_ref());
        let fix = fix.zip(written).and_then(|(fix, w)| {
            let edits = match &fix.rewrite {
                Rewrite::Callee(now) => json!([edit(w.callee_at.start, w.callee_at.end, now)]),
                Rewrite::Whole(text) => json!([edit(w.at.start, w.at.end, text)]),
                Rewrite::Unwritten => return None,
            };
            Some(if fix.safe { json!({ "edits": edits, "safe": true }) } else { json!({ "edits": edits }) })
        });
        let span = op.span;
        self.respelled.insert(crate::families::typed_spelling::span_key(&span), crate::families::typed_spelling::Respelled::Said { message, fix });
    }

    /// A typed sort's key, which answers `answers` for each member, held to
    /// the type the sort ranks by.
    fn refuse_sort_key(&mut self, op: &CollectionOpExpression, compare: SortCompare, answers: &crate::families::members::Members) {
        let takes = movement_parser::surface::table::typed_sort(compare).members;
        if crate::families::members::key_fits(answers, takes) {
            return;
        }
        let written = written_sort(op);
        let explained = crate::families::members::key_explained(answers, &[takes], written.as_ref());
        self.report(codes::BUILTIN_ARG_TYPE, format!("{} ranks the members by what its function answers, and {explained}", sort_spelling(Some(compare))), arm_span(&op.r#fn));
    }

    fn named_function_params(&mut self, written: &str, scope: ScopeId) -> Vec<ClosureParam> {
        let Resolution::Found(id) = self.resolve_named_function(written, scope) else { return Vec::new() };
        // What a function's body needs of each record parameter is learned
        // on the inference walk, which a declared return type otherwise skips.
        if self.scopes.symbol(id).kind == SymbolKind::Movement {
            self.infer_movement(id);
        }
        let symbol = self.scopes.symbol(id);
        match &symbol.types.pos {
            Some(crate::types::position::Position::Closure(closure)) => closure.params.clone(),
            _ if symbol.kind == SymbolKind::Movement => self.movement_declared_params(id).unwrap_or_default(),
            _ if symbol.kind == SymbolKind::Plugin => self.function_as_value(id).map(|plugin| plugin.params).unwrap_or_default(),
            // A value typed as a function (a parameter, a call's answer) is
            // called by the op as a direct call of it is: by its declared types.
            _ => self.called_closure(id).map(|closure| closure.params).unwrap_or_default(),
        }
    }

    /// Whether the function a name holds is a plugin's, whose arguments
    /// cross to its module (`ClosureOrigin::crosses_to_a_module`).
    fn named_function_crosses_to_a_module(&mut self, written: &str, scope: ScopeId) -> bool {
        let Resolution::Found(id) = self.resolve_named_function(written, scope) else { return false };
        let closure = self.function_as_value(id).or_else(|| self.called_closure(id));
        closure.is_some_and(|closure| closure.candidates().iter().any(|candidate| candidate.origin.crosses_to_a_module()))
    }

    /// `checkMembersFieldsInHand`: the members a collection op binds to its
    /// function's parameters, against what the function's body needs of each
    /// record parameter — the call-site check, where the op makes the call.
    fn check_members_fields_in_hand(&mut self, spelling: &str, callee: &str, params: &[(ClosureParam, bool)], members: &Members, span: Span) {
        let supplied: Vec<Option<&Ty>> = members.handed.iter().map(|handed| members.of(*handed)).collect();
        for (index, (param, _)) in params.iter().enumerate() {
            let Some(given) = supplied.get(index).copied().flatten() else { continue };
            let need = crate::types::position::parameter_need_of(param.plane.pos.as_deref());
            let member = crate::types::field::record_in(Some(given)).flatten();
            let mut handed: Vec<_> = need.zip(member).into_iter().collect();
            if let Some(field) = &param.plane.field {
                handed.extend(crate::families::arg_fit::records_at_cells(field, given));
            }
            let Some((shortfall, member)) = handed.into_iter().find_map(|(need, member)| {
                let at = format!("hands it to {callee} as '{}' (line {})", need.borrow().param, span.start.line);
                self.fields_in_hand_shortfall(&need, &member, &at).map(|shortfall| (shortfall, member))
            }) else {
                continue;
            };
            self.report(
                codes::CALL_ARG_OPAQUE_RECORD,
                format!(
                    "{callee} needs every field of {} in hand — its body {} — and '{spelling}' hands it each member of the collection, {}, {}. Copy the fields it needs into records the program holds first ('MAP(…, (r) => {{ return node {{ name: r.name, … }} }})'), or have the function read the fields it uses one by one",
                    shortfall.what,
                    shortfall.why,
                    crate::types::position::describe_position(&member),
                    shortfall.whose
                ),
                span,
            );
        }
    }

    /// `checkMembersFitParams`: the members a collection op binds to its
    /// function's parameters, against the types those parameters are written
    /// with — the call-site fit, where the op, not the author, makes the
    /// call (TypeScript refuses `["a"].map((n: number) => n)`). REDUCE's
    /// starting value is held to its accumulator, each member to the
    /// parameter after it. Refused. `plugin` is the name of the plugin the
    /// members cross to, where they cross to a module.
    fn check_members_fit_params(&mut self, op: &CollectionOpExpression, spelling: &str, (callee, plugin): (&str, Option<&str>), params: &[(ClosureParam, bool)], members: &Members) {
        let given: Vec<(Option<&Ty>, Option<&Ty>, &str, Span)> = members
            .handed
            .iter()
            .map(|handed| match handed {
                Handed::Carried => (members.carried.as_ref(), members.carried_may_hold.as_ref(), "its starting value", op.init.as_ref().map_or(op.span, |i| i.span)),
                Handed::Member => (members.element.as_ref(), members.element_may_hold.as_ref(), "each member", op.source.span),
                Handed::Position => (members.of(Handed::Position), None, "each member's position", op.source.span),
                Handed::Second => (members.second.as_ref(), None, "each member of its second list", op.second.as_ref().map_or(op.source.span, |s| s.span)),
            })
            .collect();
        for (index, (ty, may_hold, argument, span)) in given.into_iter().enumerate() {
            let Some((param, written)) = params.get(index) else { continue };
            let fit = crate::families::arg_fit::ArgFit {
                callee,
                param: Some(param),
                index,
                positional: true,
                wire: false,
                caller: Some(crate::families::arg_fit::ArgCaller { callee: callee.to_string(), argument: format!("{argument} '{spelling}' hands it") }),
            };
            let record = crate::types::field::record_in(ty).flatten();
            // What a plugin is handed crosses to its module as its own call's argument does.
            if let Some(plugin) = plugin
                && !param.optional
            {
                let declared = param.plane.field.as_ref();
                let held = crate::types::field::handle_within(ty, &crate::families::plugin_calls::held_takes(declared).walk());
                let input = crate::families::plugin_calls::WireInput { callee: plugin, name: &param.name, declared, record: record.as_ref(), value: ty, held, span };
                self.hold_at_the_wire(input, &mut |checker, sent| match &sent {
                    Some(sent) => checker.fit_member_to_param(&fit, (param, *written), (Some(sent), None, None), span),
                    None => checker.fit_member_to_param(&fit, (param, *written), (ty, may_hold, record.as_ref()), span),
                });
                continue;
            }
            self.fit_member_to_param(&fit, (param, *written), (ty, may_hold, record.as_ref()), span);
        }
    }

    /// One member an op hands its function, against the parameter it binds.
    fn fit_member_to_param(&mut self, fit: &crate::families::arg_fit::ArgFit, (param, written): (&ClosureParam, bool), (ty, may_hold, record): (Option<&Ty>, Option<&Ty>, Option<&crate::types::position::Position>), span: Span) {
        if let Some(param_ty) = &param.plane.field {
            // A parameter that took the member's own type fits it, but for what it may hold.
            if written {
                self.check_value_arg_fit(fit, param_ty, ty, (may_hold.filter(|_| record.is_none()), None, span), None);
            } else if record.is_none() {
                self.refuse_maybe_record_for_value(fit, param_ty, ty, may_hold, span);
            }
            return;
        }
        if let Some(param_pos) = param.plane.pos.as_deref().filter(|_| written) {
            self.check_call_arg_fit(fit, record, param_pos, span);
        }
    }

    /// What a function named as an op's function hands back.
    fn named_function_return(&mut self, written: &str, scope: ScopeId) -> ReturnShape {
        let Resolution::Found(id) = self.resolve_named_function(written, scope) else { return crate::families::returns::unknown_return() };
        match self.scopes.symbol(id).kind {
            SymbolKind::Movement => return self.movement_return(id),
            SymbolKind::Plugin => return self.function_as_value(id).map_or_else(crate::families::returns::unknown_return, |plugin| plugin.returns),
            _ => {}
        }
        // A closure arm hands back what it returns on every version, called
        // or not (`checkArm`).
        if let Some(crate::types::position::Position::Closure(closure)) = &self.scopes.symbol(id).types.pos {
            return closure.returns.clone();
        }
        self.called_closure(id).map_or_else(crate::families::returns::unknown_return, |closure| closure.returns)
    }
}

/// Whether a sort's function answers the literal `null` (`(r) => null`),
/// which the checker holds as no type at all: a key that is never there.
fn key_answers_null(arm: &ArmExpression) -> bool {
    let ArmExpression::Closure { closure, .. } = arm else { return false };
    match closure.body.as_slice() {
        [Statement::Return(movement_parser::ast::ReturnStatement { value: RValue::Expr { expr }, .. })] => {
            matches!(crate::slots::expression_of_slot(expr), Ok(movement_parser::lowering::expression::Expression::Static { value: movement_parser::lowering::expression::StaticValue::Null }))
        }
        _ => false,
    }
}

/// `keyReadsOffMember`: whether a sort's function reads a part off the member
/// it is handed in what it returns (`(r) => r.Name`, what `SORT(xs, Name)`
/// reads as from 5).
fn key_reads_off_member(arm: &ArmExpression) -> bool {
    use movement_parser::tree::MExpr;
    let ArmExpression::Closure { closure, .. } = arm else { return false };
    let Some(param) = closure.params.first().map(|p| p.name.as_str()) else { return false };
    fn reads(e: &MExpr, param: &str) -> bool {
        matches!(e, MExpr::Member { object, .. } if matches!(object.as_ref(), MExpr::Name { name, .. } if name.text == param))
            || crate::families::calls::expression_children(e).into_iter().any(|c| reads(c, param))
    }
    closure.body.iter().any(|statement| match statement {
        Statement::Return(ret) => {
            // A concise body that is one call is held as the call, read whole.
            let returned = match &ret.value {
                RValue::Expr { expr } => Some(expr),
                RValue::Call { call } => call.expression.as_ref(),
                _ => None,
            };
            returned.is_some_and(|slot| movement_parser::expr::parse_expression(&slot.raw).is_ok_and(|tree| reads(&tree, param)))
        }
        _ => false,
    })
}
