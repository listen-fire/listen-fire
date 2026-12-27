//! A call's arguments against the parameters they bind (`checkCallArg`):
//! each argument is checked in its own right, then held to its parameter —
//! a value against a value type (TypeScript's assignability, with its
//! excess-property check for a record literal), a record against a record
//! position. Part of the calls family (MOV_CALL_ARG_TYPE); the records
//! family's MOV_CALL_ARG_MAYBE_RECORD is raised here too.

use movement_parser::ast::{CallArg, ExprSlot, Program, Span};
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::lowering::expression::{Expression, StaticValue};

use crate::checker::Checker;
use crate::codes;
use crate::families::calls::CallReading;
use crate::families::fit::Handing;
use crate::families::plain_text::Writing;
use crate::families::plugin_calls::WireInput;
use crate::scope::{Resolution, ScopeId, SymbolId};
use crate::slots::is_bare_ident;
use crate::types::scope_env::SymbolTypes;
use crate::types::field::{Ty, strip_absent};
use crate::types::position::{ClosureParam, Position, ReturnShape, describe_position, positions_match};

/// What a call's arguments are held to: the callee as written, the
/// parameters they bind (`None`: not known), and the rest of `ArgFit`'s.
pub struct ArgsTo<'a> {
    pub callee: &'a str,
    pub params: Option<&'a [ClosureParam]>,
    pub wire: bool,
}

/// `ArgFit`: whose argument this is, the parameter it binds, and its place.
pub struct ArgFit<'a> {
    pub callee: &'a str,
    pub param: Option<&'a ClosureParam>,
    pub index: usize,
    pub positional: bool,
    /// The callee is a plugin's function: its arguments cross to a module
    /// (`hold_at_the_wire`).
    pub wire: bool,
    /// Who makes the call and what it hands, where no author wrote a call:
    /// a collection op hands each member to its function.
    pub caller: Option<ArgCaller>,
}

pub struct ArgCaller {
    pub callee: String,
    pub argument: String,
}

/// `calleeWords`: the callee as a diagnostic names it.
fn callee_words(fit: &ArgFit) -> String {
    fit.caller.as_ref().map_or_else(|| format!("'{}'", fit.callee), |caller| caller.callee.clone())
}

impl ArgFit<'_> {
    fn field_type(&self) -> Option<&Ty> {
        self.param.and_then(|p| p.plane.field.as_ref())
    }

    fn pos_type(&self) -> Option<&Position> {
        self.param.and_then(|p| p.plane.pos.as_deref())
    }
}

/// What an argument hands over, as the call check typed it before holding
/// it to its parameter: a record it holds (a bound record, a node, a
/// write, a call's record), else a value's type, what the value may hold
/// where its type cannot say, and a string literal written in place (the
/// literal judged against a closed option set). Neither a record nor a
/// type: code, a type, or what the check could not type.
#[derive(Debug, Clone, Default)]
pub struct Handed {
    pub record: Option<Position>,
    pub value: Option<Ty>,
    pub may_hold: Option<Ty>,
    pub literal: Option<String>,
    /// The function a call written as the argument is, for a message to name.
    pub call: Option<String>,
}

impl Handed {
    fn record(position: Option<Position>) -> Handed {
        Handed { record: position, ..Handed::default() }
    }

    pub fn is_typed(&self) -> bool {
        self.record.is_some() || self.value.is_some()
    }
}

/// Whether a value handed over stands where a parameter asks for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandedFit {
    Fits,
    Misfit,
    /// The checker cannot say: a record whose identity the two checks
    /// cannot compare, or one the comparison does not reach.
    CannotSay,
}

/// What a record falls short of a parameter's need by (`fieldsInHandShortfall`).
pub struct Shortfall {
    pub what: String,
    pub why: String,
    pub whose: &'static str,
}

/// The argument as the one fit names it (`fit_record_value`).
fn taker(fit: &ArgFit) -> crate::families::plain_text::Taker {
    crate::families::plain_text::Taker {
        takes: format!("{} expects", callee_words(fit)),
        after: describe_arg_place(fit),
        written: None,
        place: crate::families::plain_text::Place::Argument,
        remedy: crate::binding_types::absence_remedy(fit.param.and_then(|param| param.written.as_ref())),
    }
}

/// How a message names the argument: what an op hands, where it hands it.
fn argument_words(fit: &ArgFit) -> String {
    fit.caller.as_ref().map_or_else(|| "this argument".to_string(), |caller| caller.argument.clone())
}

/// `describeArgPlace`: a positional argument is named for the author.
pub(crate) fn describe_arg_place(fit: &ArgFit) -> String {
    if !fit.positional {
        return String::new();
    }
    match fit.param {
        Some(param) => format!(" for '{}' (argument {})", param.name, fit.index + 1),
        None => format!(" (argument {})", fit.index + 1),
    }
}

/// `stringLiteralOf`.
pub(crate) fn string_literal_of(expr: Option<&Expression>) -> Option<&str> {
    match expr {
        Some(Expression::Static { value: StaticValue::String(text) }) => Some(text),
        _ => None,
    }
}

/// `planeOfReturn` for a call's value: a name bound to it is on the plane
/// the callee's `return` was written on; a return nobody could type binds
/// neither.
pub fn types_of_return(returned: &ReturnShape) -> SymbolTypes {
    if !returned.returns {
        return SymbolTypes::default();
    }
    if let Some(field) = &returned.plane.field {
        return SymbolTypes { field: Some(field.clone()), may_hold: returned.may_hold.clone(), ..SymbolTypes::default() };
    }
    if let Some(pos) = &returned.plane.pos {
        return SymbolTypes { pos: Some((**pos).clone()), ..SymbolTypes::default() };
    }
    SymbolTypes { may_hold: returned.may_hold.clone(), ..SymbolTypes::default() }
}

impl Checker<'_> {
    /// `movementParams`: a movement's parameters with the types they declare,
    /// resolved where the movement is declared. An unannotated one has none.
    /// An imported movement carries the library's declaration.
    pub fn movement_declared_params(&self, id: SymbolId) -> Option<Vec<ClosureParam>> {
        let info = self.listens.movement_info(id)?;
        let function = self.movement_declaration(id).map_or_else(|| self.scopes.symbol(id).name.clone(), |(movement, _)| movement.name.clone());
        let of = crate::binding_types::ParamOf { owner: Some(crate::binding_types::NeedOwner::Function(self.declared_id(id))), function };
        Some(
            info.params
                .iter()
                .map(|param| ClosureParam::of(param, param.type_.as_ref().map(|t| self.declared_param_plane(&of, param, t, info.decl_scope)).unwrap_or_default()))
                .collect(),
        )
    }

    /// `movementReturnType`: what a call of a movement hands back — what it
    /// declares, else what its body was found to hand back. A
    /// call reached while that body is still being walked gets the unknown.
    /// An imported movement answers with its library declaration.
    pub fn movement_return(&mut self, id: SymbolId) -> ReturnShape {
        let Some((movement, declared_in)) = self.movement_declaration(id) else { return crate::families::returns::unknown_return() };
        let Some(written) = movement.return_type.as_ref() else {
            self.infer_movement(id);
            return self.movement_inferred_return(id).unwrap_or_else(crate::families::returns::unknown_return);
        };
        ReturnShape { returns: true, plane: self.plane_type_of(written, declared_in), may_hold: None }
    }

    /// Each argument checked, and held to the parameter it binds — by name,
    /// or by its place among the callee's parameters. When a check notes
    /// fires, what each argument hands over (`None`: nothing noted).
    pub fn check_call_args(&mut self, to: &ArgsTo, args: &[CallArg], scope: ScopeId) -> Vec<Option<Handed>> {
        let mut handed = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let param = to.params.and_then(|params| {
                let name = arg.name().or_else(|| params.get(index).map(|p| p.name.as_str()))?;
                params.iter().find(|p| p.name == name)
            });
            let fit = ArgFit { callee: to.callee, param, index, positional: arg.name().is_none(), wire: to.wire, caller: None };
            handed.push(self.check_call_arg(&fit, arg, scope));
        }
        handed
    }

    /// What an argument hands over, when the check notes fires.
    fn noting_handed(&self, handed: impl FnOnce() -> Handed) -> Option<Handed> {
        self.fires.is_some().then(handed)
    }

    /// `checkCallArg`: one argument, in its own right and against its parameter.
    fn check_call_arg(&mut self, fit: &ArgFit, arg: &CallArg, scope: ScopeId) -> Option<Handed> {
        match arg {
            CallArg::Expr { expr, .. } => self.check_expr_arg(fit, expr, scope),
            CallArg::Write { write, .. } => {
                self.refuse_handler_in_call(write);
                let handed = Handed::record(self.check_write(write, scope, true).handle);
                if fit.wire {
                    self.refuse_plugin_record_in_place(fit, arg);
                    return self.noting_handed(|| handed);
                }
                self.fit_handed(fit, &handed, None, ("", write.span))
            }
            CallArg::Node { node, .. } => {
                let handed = Handed::record(self.check_node_literal(node, scope));
                if fit.wire && !crate::families::plugin_calls::is_structured_or_open(fit.param.and_then(|param| param.plane.field.as_ref())) {
                    self.refuse_plugin_record_in_place(fit, arg);
                    return self.noting_handed(|| handed);
                }
                self.hold_to_param(fit, &handed, None, None, ("", node.span))
            }
            CallArg::Closure { closure, span, .. } => {
                // A plugin's argument is never closure-typed: the mismatch is
                // the error, so the closure is not checked against nothing.
                if fit.wire {
                    self.report(
                        codes::CALL_ARG_TYPE,
                        format!("The argument{} to '{}' is a function written in place, and a plugin takes a value, not a function", describe_arg_place(fit), fit.callee),
                        *span,
                    );
                    return None;
                }
                let label = format!("the argument{} to '{}'", describe_arg_place(fit), fit.callee);
                // The parameter's closure type supplies the types its
                // parameters leave out (contextual typing).
                let supplied = fit.field_type().and_then(closure_of_value).map_or(0, |expected| expected.params.len());
                let body = self.check_closure_as(closure, scope, None, &label, supplied);
                // Held to the parameter's type with what its body hands back.
                let returns = self.closure_returns(closure, body.value, scope);
                let value = self.closure_type(closure, scope).map(|c| Ty::record(Some(Position::Closure(crate::types::position::ClosureType { returns, ..c }))));
                if let Some(param) = fit.field_type() {
                    self.check_value_arg_fit(fit, param, value.as_ref(), (None, None, *span), None);
                } else if let Some(param) = fit.pos_type() {
                    self.report(
                        codes::CALL_ARG_TYPE,
                        format!(
                            "'{}' expects {}{}, but this argument is a closure — a record parameter takes a record; declare the parameter as a closure type ('<() => <text>>') to pass a function",
                            fit.callee,
                            describe_position(param),
                            describe_arg_place(fit)
                        ),
                        *span,
                    );
                }
                // Code: no value a run can be started on.
                self.noting_handed(Handed::default)
            }
            CallArg::Type { span, .. } => {
                self.report(
                    codes::CALL_ARG_TYPE,
                    format!(
                        "The argument{} to '{}' is a type, which is not a value an argument can carry — only a built-in that takes one (MAP, FILTER, REDUCE, GROUPBY, KEYBY, MEMBERS) is handed one",
                        describe_arg_place(fit),
                        fit.callee
                    ),
                    *span,
                );
                self.noting_handed(Handed::default)
            }
            CallArg::Call { call, .. } => match self.read_call_recorded(call, scope) {
                // A built-in called here is the value it computes.
                CallReading::Value(expr) => self.check_expr_arg(fit, &expr, scope),
                CallReading::Refused { code, message, span } => {
                    self.report(code, message, span);
                    self.noting_handed(Handed::default)
                }
                _ => {
                    let value = self.check_call(call, scope);
                    // A call that hands back nothing is no argument, as
                    // TypeScript refuses a `void` for a typed parameter: it
                    // is refused as a bound one is, whatever it is handed to.
                    self.note_bound_self_call(&call.callee, call.span, scope);
                    if self.plugin_without_output(&call.callee, scope) {
                        self.report_plugin_hands_back_nothing(&call.callee, call.span);
                        return self.noting_handed(Handed::default);
                    }
                    if self.callee_returns(&call.callee, scope) == Some(false) {
                        self.report_call_returns_nothing(&call.callee, call.span);
                        return self.noting_handed(Handed::default);
                    }
                    if self.refuse_call_that_may_return_nothing(&call.callee, scope, call.span) {
                        return self.noting_handed(Handed::default);
                    }
                    let handed = Handed {
                        record: crate::binding_types::held_record_of(value.plane.pos.as_deref(), value.plane.field.as_ref()),
                        value: value.plane.field.clone(),
                        may_hold: value.may_hold.clone(),
                        literal: None,
                        call: Some(call.callee.clone()),
                    };
                    self.hold_to_param(fit, &handed, None, None, (&format!("{}(…)", call.callee), call.span))
                }
            },
        }
    }

    /// `checkCallArg`'s expression case.
    fn check_expr_arg(&mut self, fit: &ArgFit, expr: &ExprSlot, scope: ScopeId) -> Option<Handed> {
        // The options record is held member by member (`hold_options_at_the_wire`).
        let held_takes = (fit.wire && !fit.param.is_some_and(|param| param.optional)).then(|| crate::families::plugin_calls::held_takes(fit.param.and_then(|param| param.plane.field.as_ref())));
        let typed = self.check_expr_slot_with(expr, scope, crate::checker::SlotOptions { held_takes, ..crate::checker::SlotOptions::default() });
        let arg_type = self.bare_slot_position_type(expr, scope);
        let handed = Handed {
            record: crate::binding_types::held_record_of(arg_type.as_ref(), typed.ty.as_ref()),
            value: typed.ty.clone(),
            may_hold: typed.may_hold.clone(),
            literal: string_literal_of(typed.expr.as_ref()).map(str::to_string),
            call: None,
        };
        self.hold_to_param(fit, &handed, typed.held, Some((expr, scope).into()), (expr.raw.trim(), expr.span))
    }

    /// One argument's value, however it is written, against its parameter:
    /// the function's fit, and for a plugin's argument what can cross to a
    /// module, by the one rule `settle_at_the_wire` keeps.
    pub(crate) fn hold_to_param(&mut self, fit: &ArgFit, handed: &Handed, held: Option<crate::types::field::HeldHandle>, written: Option<Writing<'_>>, (raw, span): (&str, Span)) -> Option<Handed> {
        let Some(param) = fit.param.filter(|_| fit.wire) else { return self.fit_handed(fit, handed, written, (raw, span)) };
        if param.optional {
            self.hold_options_at_the_wire(fit, handed, written, (raw, span));
            return self.noting_handed(|| handed.clone());
        }
        let record = handed.record.clone().or_else(|| crate::types::field::record_in(handed.value.as_ref()).flatten());
        let input = WireInput {
            callee: fit.callee,
            name: &param.name,
            declared: param.plane.field.as_ref(),
            record: record.as_ref(),
            value: handed.value.as_ref(),
            held,
            span,
        };
        self.hold_at_the_wire(input, &mut |checker, sent| {
            let sent = sent.map(|value| Handed { value: Some(value), call: handed.call.clone(), ..Handed::default() });
            checker.fit_handed(fit, sent.as_ref().unwrap_or(handed), written, (raw, span));
        });
        self.noting_handed(|| handed.clone())
    }

    /// One argument's value, however it is written, against its parameter:
    /// the one fit of its kind, and a record's fields against what the
    /// callee's body needs of it.
    pub(crate) fn fit_handed(&mut self, fit: &ArgFit, handed: &Handed, written: Option<Writing<'_>>, (raw, span): (&str, Span)) -> Option<Handed> {
        if let Some(param) = fit.field_type() {
            let value = handed.record.as_ref().map(crate::types::field::value_of_record).or_else(|| handed.value.clone());
            self.check_value_arg_fit(fit, param, value.as_ref(), (handed.may_hold.as_ref(), written, span), handed.call.as_deref());
            if let Some(value) = &value {
                for (need, record) in records_at_cells(param, value) {
                    if self.report_fields_in_hand_shortfall(fit, &need, &record, span) {
                        break;
                    }
                }
            }
        } else if let Some(param) = fit.pos_type() {
            self.fit_record_value((handed.record.as_ref(), handed.value.as_ref(), handed.may_hold.as_ref()), param, &taker(fit), (raw, span));
            let in_hand = handed.record.clone().or_else(|| crate::types::field::record_in(handed.value.as_ref()).flatten());
            self.check_arg_fields_in_hand(fit, in_hand.as_ref(), span);
        }
        self.noting_handed(|| handed.clone())
    }

    /// `checkArgFieldsInHand`: a record argument against what the callee's
    /// body needs of it (`FieldsNeed`) — TypeScript's parameter-versus-
    /// argument check, on whether the record's fields are in hand. The
    /// calling function's own parameter, passed on, takes on the callee's
    /// need instead: its callers answer for it.
    fn check_arg_fields_in_hand(&mut self, fit: &ArgFit, arg: Option<&Position>, span: Span) {
        let (Some(need), Some(arg)) = (crate::types::position::parameter_need_of(fit.pos_type()), arg) else { return };
        self.report_fields_in_hand_shortfall(fit, &need, arg, span);
    }

    /// One record an argument hands over against one cell of its parameter;
    /// true when it falls short (and that is reported).
    fn report_fields_in_hand_shortfall(&mut self, fit: &ArgFit, need: &crate::types::position::NeedRef, arg: &Position, span: Span) -> bool {
        let param = need.borrow().param.clone();
        let Some(shortfall) = self.fields_in_hand_shortfall(need, arg, &format!("passes it to '{}' as '{param}' (line {})", fit.callee, span.start.line)) else { return false };
        self.report(
            codes::CALL_ARG_OPAQUE_RECORD,
            format!(
                "'{callee}' needs every field of {} in hand — its body {} — and this argument is {}, {}{}. Copy the fields it needs into a record the program holds and pass that ('node {{ name: r.name, … }}'), or have '{callee}' read the fields it uses one by one",
                shortfall.what,
                shortfall.why,
                describe_position(arg),
                shortfall.whose,
                describe_arg_place(fit),
                callee = fit.callee
            ),
            span,
        );
        true
    }

    /// `fieldsInHandShortfall`: what `record` falls short of `need` by, if
    /// anything — the fields of the record itself, or of the records reached
    /// through its edges. A record that is itself a parameter of the function
    /// being checked, with its fields in hand there, files `need` as its own
    /// (`passedTo`, said `at`).
    pub(crate) fn fields_in_hand_shortfall(&self, need: &crate::types::position::NeedRef, record: &Position, at: &str) -> Option<Shortfall> {
        use crate::types::position::{FieldsReach, fields_needed_by, parameter_need_of};
        let in_hand = self.holds_fields_in_hand(record);
        let own = parameter_need_of(Some(record));
        if in_hand && let Some(own) = own {
            let already = std::rc::Rc::ptr_eq(&own, need) || own.borrow().passed_to.iter().any(|(onward, _)| std::rc::Rc::ptr_eq(onward, need));
            if !already {
                own.borrow_mut().passed_to.push((need.clone(), at.to_string()));
            }
            return None;
        }
        let param = need.borrow().param.clone();
        let why = if in_hand { None } else { fields_needed_by(need, FieldsReach::Record, &mut Vec::new()) };
        if let Some(why) = why {
            return Some(Shortfall { what: format!("'{param}'"), why, whose: "whose fields are read from its system one at a time" });
        }
        if self.holds_reached_fields_in_hand(record) {
            return None;
        }
        let why = fields_needed_by(need, FieldsReach::Reached, &mut Vec::new())?;
        Some(Shortfall { what: format!("the records '{param}' leads to"), why, whose: "whose linked records are the system's, read one field at a time" })
    }

    /// `holdsReachedFieldsInHand`: does the checker hold the fields of the
    /// records reached through this record's edges? A walked child of a
    /// system's record is the system's record; a record the run built (or
    /// extracted, or a declared shape's) holds its children, unless it holds
    /// a system's records by reference.
    fn holds_reached_fields_in_hand(&self, position: &Position) -> bool {
        let declared = |instance: &crate::types::position::InstanceRef| instance.declared.is_some_and(|symbol| self.nodes.is_local(symbol));
        match position {
            Position::Extract { .. } => true,
            Position::Local(_) => crate::families::records::live_reference_within(position, &declared, &String::new).is_none(),
            Position::MaybeEmpty(of) => self.holds_reached_fields_in_hand(of),
            Position::OneOf(members) => members.iter().all(|member| self.holds_reached_fields_in_hand(member)),
            Position::Handle(handle) => declared(&handle.instance),
            Position::Position(record) => declared(&record.instance),
            Position::Union(union) => declared(&union.instance),
            Position::Meta { .. } | Position::Closure(_) => false,
        }
    }

    /// `bareSlotPositionType`: the record a bare name denotes.
    pub(crate) fn bare_slot_position_type(&self, slot: &ExprSlot, scope: ScopeId) -> Option<Position> {
        let trimmed = slot.raw.trim();
        if !is_bare_ident(trimmed) {
            return None;
        }
        let Resolution::Found(id) = self.scopes.resolve(scope, trimmed) else { return None };
        let types = &self.scopes.symbol(id).types;
        crate::binding_types::held_record_of(types.pos.as_ref(), types.field.as_ref())
    }

    /// What a value an op hands its function may hold, against the
    /// function's value parameter, where nothing else of it is judged.
    pub(crate) fn refuse_maybe_record_for_value(&mut self, fit: &ArgFit, param: &Ty, value: Option<&Ty>, may_hold: Option<&Ty>, span: Span) {
        let handing = Handing { value: value.cloned(), may_hold, written: None, this: argument_words(fit), call: None, span };
        self.fit_may_hold(&handing, param, &taker(fit));
    }

    /// `checkValueArgFit`: a value argument against a value parameter: what
    /// it may hold where its type cannot say, and the argument as written
    /// with the scope it is written in (`None` where no author wrote it).
    pub(crate) fn check_value_arg_fit(&mut self, fit: &ArgFit, param_ty: &Ty, arg_ty: Option<&Ty>, (may_hold, written, span): (Option<&Ty>, Option<Writing<'_>>, Span), call: Option<&str>) {
        let handing = Handing { value: arg_ty.cloned(), may_hold, written, this: argument_words(fit), call: call.map(str::to_string), span };
        self.fit_value(handing, param_ty, &taker(fit));
    }

    /// `reportEnumLiteral`: a string literal against a closed option set.
    /// True when the target is one (the literal has then been judged).
    pub(crate) fn report_enum_literal(&mut self, literal: &str, target: &Ty, span: Span) -> bool {
        if !matches!(target, Ty::Enum { .. }) {
            return false;
        }
        if let Some(diagnostic) = crate::families::values::check_enum_literal(literal, target) {
            let mut reported = crate::diagnostic::Diagnostic::error(diagnostic.code, diagnostic.message, span);
            reported.severity = diagnostic.severity;
            self.push(reported);
        }
        true
    }

    /// `checkCallArgFit`: a record no author wrote (a member an op hands its
    /// function) against the parameter's position.
    pub(crate) fn check_call_arg_fit(&mut self, fit: &ArgFit, arg: Option<&Position>, param: &Position, span: Span) {
        let Some(arg) = arg else { return };
        self.fit_record_value((Some(arg), None, None), param, &taker(fit), ("", span));
    }
}

/// Why a record does not stand where a parameter asks for one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordMisfit {
    /// A node the run built lacks what the parameter's structure asks, said.
    Shape(String),
    /// A record that does not carry what the declared node `node` asks, said.
    Declared { node: String, misfit: String },
    /// Another record type, or a record of another system.
    Position,
}

/// Each record a value hands over, with the cell of the place in the
/// parameter's value type it stands at (`with_parameter_cells`): a list's
/// members by the list's, a written record's keys by their own. Where the two
/// types do not line up, every record the value holds answers to every cell
/// the parameter's place carries, so nothing handed over goes unjudged.
pub fn records_at_cells(param: &Ty, handed: &Ty) -> Vec<(crate::types::position::NeedRef, Position)> {
    let mut found = Vec::new();
    let mut cells = Vec::new();
    cells_within(param, &mut cells, &mut std::collections::HashSet::new());
    if !cells.is_empty() {
        pair_records(param, handed, &mut found, &mut std::collections::HashSet::new());
    }
    found
}

/// A pair of parts an inferred type shares is met once (`seen`).
fn pair_records(param: &Ty, handed: &Ty, found: &mut Vec<(crate::types::position::NeedRef, Position)>, seen: &mut std::collections::HashSet<(*const Ty, *const Ty)>) {
    if !seen.insert((std::ptr::from_ref(param), std::ptr::from_ref(handed))) {
        return;
    }
    match (strip_absent(param), strip_absent(handed)) {
        (_, Ty::Union(members)) => members.iter().for_each(|member| pair_records(param, member, found, seen)),
        (_, Ty::Branded { of, .. }) => pair_records(param, of, found, seen),
        (Ty::Branded { of, .. }, _) => pair_records(of, handed, found, seen),
        (Ty::List { of, .. }, Ty::List { of: members, .. }) => pair_records(of, members, found, seen),
        (Ty::List { of: asked, .. }, Ty::Tuple { .. }) => each_member(handed, &mut |slot| pair_records(asked, slot, found, seen)),
        (Ty::Dict { of, shape: Some(keys) }, Ty::Dict { shape: Some(handed_keys), .. }) => {
            for (key, member) in &handed_keys.0 {
                let Some(member) = member else { continue };
                match keys.0.get(key).and_then(Option::as_ref) {
                    Some(asked) => pair_records(asked, member, found, seen),
                    None => pair_records(of, member, found, seen),
                }
            }
        }
        (Ty::Record(Some(asked)), Ty::Record(Some(record))) => {
            if let Some(need) = crate::types::position::parameter_need_of(Some(asked)) {
                found.push((need, (**record).clone()));
            }
        }
        (asked, held) => {
            let mut cells = Vec::new();
            cells_within(asked, &mut cells, &mut std::collections::HashSet::new());
            if cells.is_empty() {
                return;
            }
            let mut records = Vec::new();
            records_within(held, &mut records, &mut std::collections::HashSet::new());
            for need in &cells {
                found.extend(records.iter().map(|record| (need.clone(), record.clone())));
            }
        }
    }
}

/// Every parameter cell a value type carries; a shared part is met once.
fn cells_within(ty: &Ty, cells: &mut Vec<crate::types::position::NeedRef>, seen: &mut std::collections::HashSet<*const Ty>) {
    if !seen.insert(std::ptr::from_ref(ty)) {
        return;
    }
    match ty {
        Ty::Record(Some(position)) => {
            if let Some(need) = crate::types::position::parameter_need_of(Some(position)) {
                cells.push(need);
            }
        }
        other => each_member(other, &mut |member| cells_within(member, cells, seen)),
    }
}

/// Every record a value holds, at any depth; a part an inferred type
/// shares is met once (`seen`).
fn records_within(ty: &Ty, records: &mut Vec<Position>, seen: &mut std::collections::HashSet<*const Ty>) {
    if !seen.insert(std::ptr::from_ref(ty)) {
        return;
    }
    match ty {
        Ty::Record(Some(position)) if !matches!(**position, Position::Closure(_)) => records.push((**position).clone()),
        other => each_member(other, &mut |member| records_within(member, records, seen)),
    }
}

/// The value types one level inside `ty`.
fn each_member(ty: &Ty, visit: &mut dyn FnMut(&Ty)) {
    match ty {
        Ty::List { of, .. } | Ty::MaybeAbsent(of) | Ty::Branded { of, .. } => visit(of),
        Ty::Union(members) => members.iter().for_each(|member| visit(member)),
        Ty::Tuple { of, rest } => {
            of.iter().flatten().for_each(|slot| visit(slot));
            if let Some(of) = rest.as_ref().and_then(|rest| rest.of.as_ref()) {
                visit(of);
            }
        }
        Ty::Dict { of, shape } => {
            visit(of);
            shape.iter().flat_map(|shape| shape.0.values().flatten()).for_each(|member| visit(member));
        }
        Ty::Record(_)
        | Ty::Text
        | Ty::Number
        | Ty::Boolean
        | Ty::Date
        | Ty::Datetime
        | Ty::File
        | Ty::Json
        | Ty::Absent
        | Ty::Never
        | Ty::Enum { .. }
        | Ty::Owned(_)
        | Ty::HeldRecord(_) => {}
    }
}

/// Whether a record at `arg` stands where `param` asks for one, as a call's
/// argument is held to its parameter; `None` where the checker cannot say.
pub fn record_arg_fit(arg: &Position, param: &Position) -> Option<Result<(), RecordMisfit>> {
    if matches!(arg, Position::Local(_)) {
        return Some(crate::families::nodes::structural_misfit(arg, param).map_or(Ok(()), |misfit| Err(RecordMisfit::Shape(misfit))));
    }
    // A declared node belongs to no system, so there is no identity to
    // match: the argument fits when it carries the structure.
    if let Position::Position(p) = param
        && p.instance.declared.is_some()
    {
        return Some(crate::families::nodes::declared_param_misfit(arg, p).map_or(Ok(()), |misfit| Err(RecordMisfit::Declared { node: p.position.clone(), misfit })));
    }
    // One of several records is asked for, a declared node among them: a
    // record fits where it fits one of them, each by its own rule above, so
    // a declared node by structure; one of several records fits where each
    // of its members does (TypeScript's `A1 | B1` into a twin `A2 | B2`).
    if let Position::OneOf(members) = param
        && members.iter().any(|member| matches!(member, Position::Position(p) if p.instance.declared.is_some()))
    {
        let fit = |f: &Option<Result<(), RecordMisfit>>| matches!(f, Some(Ok(())));
        let misfit = |f: &Option<Result<(), RecordMisfit>>| matches!(f, Some(Err(_)));
        return match arg {
            Position::OneOf(args) => {
                let fits: Vec<_> = args.iter().map(|arg| record_arg_fit(arg, param)).collect();
                if fits.iter().any(misfit) { Some(Err(RecordMisfit::Position)) } else { fits.iter().all(fit).then_some(Ok(())) }
            }
            _ => {
                let fits: Vec<_> = members.iter().map(|member| record_arg_fit(arg, member)).collect();
                if fits.iter().any(fit) { Some(Ok(())) } else { fits.iter().all(misfit).then_some(Err(RecordMisfit::Position)) }
            }
        };
    }
    positions_match(arg, param).map(|fits| if fits { Ok(()) } else { Err(RecordMisfit::Position) })
}

/// The parameters of the top level function `function` that `program`
/// declares, typed where it is declared, as a call's arguments are held to
/// them; `None` when the program declares no such function.
pub fn function_params(program: &Program, catalog: &CatalogSnapshot, options: crate::CheckOptions, function: &str) -> Option<Vec<ClosureParam>> {
    let (_, checker) = crate::run_check(program, catalog, options);
    declared_params(&checker, function)
}

/// `function_params`, beside the check's answer for the same program, from
/// one check: a node a fire hands data to is read by the types it stamps.
pub fn function_params_answered(program: &Program, catalog: &CatalogSnapshot, options: crate::CheckOptions, function: &str) -> (Option<Vec<ClosureParam>>, crate::answer::Answer) {
    let asked = crate::answer::Asked::default();
    let ran = crate::answer::Ran::of(program, catalog, options, asked);
    let params = declared_params(&ran.checker, function);
    (params, ran.answer(program, catalog, asked))
}

pub(crate) fn declared_params(checker: &crate::checker::Checker<'_>, function: &str) -> Option<Vec<ClosureParam>> {
    let Resolution::Found(id) = checker.scopes.resolve(ScopeId(0), function) else { return None };
    if checker.scopes.symbol(id).kind != crate::scope::SymbolKind::Movement || checker.movement_declaration(id).is_none_or(|(movement, _)| movement.listen_handler) {
        return None;
    }
    checker.movement_declared_params(id)
}

/// Whether a record handed over by a fire, typed by the waiting text's
/// check, stands where `param`, typed by the current text's, asks for one:
/// `record_arg_fit`, as the engine judges a record that arrives
/// (movement-engine `fire.rs`, `Wanted::misfit`), with what the engine
/// decides otherwise. A node the run built arrives as data, and data never
/// meets a parameter that takes only systems' records; a system is its
/// address as the engine reads it (both positions are given so,
/// `as_the_engine_addresses`); and a misfit that rests on the identity of a
/// system known only within one check cannot be said.
pub(crate) fn judge_record_handed(record: &Position, param: &Position) -> HandedFit {
    if matches!(record, Position::Local(_)) && takes_only_systems_records(param) {
        return HandedFit::Misfit;
    }
    match record_arg_fit(record, param) {
        Some(Ok(())) => HandedFit::Fits,
        Some(Err(RecordMisfit::Position)) if rests_on_identity(record) || rests_on_identity(param) => HandedFit::CannotSay,
        Some(Err(_)) => HandedFit::Misfit,
        None => HandedFit::CannotSay,
    }
}

/// Whether every record `param` takes is a system's (the engine's
/// `Wanted::Record`): no declared node among them, which a node's data
/// may stand for.
pub(crate) fn takes_only_systems_records(param: &Position) -> bool {
    let of_a_system = |instance: &crate::types::position::InstanceRef| instance.declared.is_none();
    match param {
        Position::Meta { instance } => of_a_system(instance),
        Position::Position(p) => of_a_system(&p.instance),
        Position::Union(u) => of_a_system(&u.instance),
        Position::Handle(h) => of_a_system(&h.instance),
        Position::MaybeEmpty(of) => takes_only_systems_records(of),
        Position::OneOf(members) => members.iter().all(takes_only_systems_records),
        Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => false,
    }
}

/// `position` with each system's address as the engine compares two
/// (movement-engine `fire.rs`, `System::of`, of a construction as
/// `run.rs` `instance_binding_of` reads it): a rehearsal's `dry_run`
/// argument is no part of it; where the adapter names no credential
/// argument, neither is `credentials`, which is read as the credential; a
/// literal given as the credential names none; and each other argument is
/// compared as the engine reads it (`as_the_engine_reads`). An address with
/// an argument written in single quotes, which the engine compares quotes
/// and all, is not compared. The call check keeps its address as it is, so
/// this is the fire comparison's alone.
pub(crate) fn as_the_engine_addresses(position: &Position, catalog: &CatalogSnapshot) -> Position {
    use crate::families::systems::DRY_RUN_ARG;
    use crate::types::position::{Instance, InstanceRef, SystemAddress};
    const CREDENTIALS: &str = "credentials";
    let rebuilt = |instance: &InstanceRef| -> InstanceRef {
        let Some(address) = instance.address.as_ref() else { return instance.clone() };
        let names_a_credential = catalog.adapter(&address.adapter).and_then(movement_parser::catalog::helpers::credential_arg_of).is_some();
        let construction = address.args.iter().filter(|(name, _)| name != DRY_RUN_ARG && (names_a_credential || name != CREDENTIALS));
        let read = construction.map(|(name, value)| match address.single_quoted.contains(name) {
            true => None,
            false => as_the_engine_reads(value).map(|value| (name.clone(), value)),
        });
        let args: Option<Vec<(String, String)>> = read.collect();
        let credential = address.credential.clone().filter(|credential| {
            // A name the engine reads (`unwrap_credential_arg`, so `true`, `false` and `null` among them) is kept; so is anything not plainly a literal, in doubt; a literal that names none is no credential.
            movement_parser::catalog::helpers::unwrap_credential_arg(credential).is_some() || !matches!(crate::slots::expression_of_text(credential), Ok(Expression::Static { .. }))
        });
        if args.as_ref() == Some(&address.args) && credential == address.credential {
            return instance.clone();
        }
        let address = args.map(|args| SystemAddress { args, credential, ..address.clone() });
        std::rc::Rc::new(Instance {
            name: instance.name.clone(),
            schema: instance.schema.clone(),
            declared: instance.declared,
            adapter: instance.adapter.clone(),
            address,
            held_from: instance.held_from.clone(),
        })
    };
    match position {
        Position::Meta { instance } => Position::Meta { instance: rebuilt(instance) },
        Position::Position(p) => Position::Position(crate::types::position::RecordPosition { instance: rebuilt(&p.instance), ..p.clone() }),
        Position::Union(u) => Position::Union(crate::types::position::UnionPosition { instance: rebuilt(&u.instance), ..u.clone() }),
        Position::Handle(h) => Position::Handle(crate::types::position::HandlePosition { instance: rebuilt(&h.instance), ..h.clone() }),
        Position::MaybeEmpty(of) => Position::MaybeEmpty(Box::new(as_the_engine_addresses(of, catalog))),
        Position::OneOf(members) => Position::OneOf(members.iter().map(|member| as_the_engine_addresses(member, catalog)).collect()),
        other => other.clone(),
    }
}

/// A construction argument's value as the engine compares it: the text
/// written, one pair of double quotes taken off (movement-engine
/// `write.rs`, `unquote_construction_arg`, which `fire.rs` `System::of`
/// applies; re-implemented here, as the checker cannot depend on the
/// engine). `spelled` is the JSON the checker's address holds, so `1` and
/// `"1"` read as one value, as the engine reads them. None where the two
/// readings may part: quoted text the language also reads as a number it
/// spells otherwise (`"1e3"` against a written `1e3`, which the checker
/// spells `1000`); such an address is then not compared.
fn as_the_engine_reads(spelled: &str) -> Option<String> {
    use movement_parser::lowering::expression::{Expression, StaticValue};
    let t = spelled.trim();
    if !(t.len() >= 2 && t.starts_with('"') && t.ends_with('"')) {
        return Some(t.to_string());
    }
    let text = t[1..t.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\");
    match crate::slots::expression_of_text(&text) {
        Ok(Expression::Static { value: StaticValue::Number(n) }) if serde_json::to_string(&n).ok().as_deref() != Some(text.as_str()) => None,
        _ => Some(text),
    }
}

/// Whether a record at `position` is of a system known only within one
/// check: one constructed with an argument that is not a literal, or a
/// node declaration's own (its identity is a symbol of that check). Two
/// checks cannot tell whether two such records are of one system.
fn rests_on_identity(position: &Position) -> bool {
    let unaddressed = |instance: &crate::types::position::InstanceRef| instance.address.is_none();
    match position {
        Position::Meta { instance } => unaddressed(instance),
        Position::Position(p) => unaddressed(&p.instance),
        Position::Union(u) => unaddressed(&u.instance),
        Position::Handle(h) => unaddressed(&h.instance),
        Position::MaybeEmpty(of) => rests_on_identity(of),
        Position::OneOf(members) => members.iter().any(rests_on_identity),
        Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => false,
    }
}

/// `closureOfValue`: the closure a value type is (every member of a union one).
fn closure_of_value(ty: &Ty) -> Option<crate::types::position::ClosureType> {
    match strip_absent(ty) {
        Ty::Record(Some(position)) => match position.as_ref() {
            Position::Closure(closure) => Some(closure.clone()),
            _ => None,
        },
        _ => None,
    }
}
