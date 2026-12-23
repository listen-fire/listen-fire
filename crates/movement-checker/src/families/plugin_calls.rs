//! A plugin called as a function (`checkPluginApplication`): a function
//! whose body is not visible, so everything a call needs has to be declared
//! — what running it does, what it hands back, what it runs on. Its
//! arguments are named, held to the types it declares, and the call's value
//! is the output it declares. Part of the calls family; MOV_PLUGIN_FED_BY_EXTRACTION and the
//! MOV_THROUGH_* argument rules the extraction family's (a `through [ … ]`
//! stage reads its arguments by the same rules).

use std::collections::HashSet;

use movement_parser::ast::{CallArg, CallStatement, Span};
use movement_parser::catalog::plugin_args::{PluginCallSite, PluginCount, PluginCountProblem};
use movement_parser::catalog::types::{FieldType as SchemaFieldType, PluginOutput, PluginSpec};
use movement_parser::lowering::expression::Expression;

use crate::checker::Checker;
use crate::families::plain_text::{ParsedValue, Writing};
use crate::codes;
use crate::scope::SymbolId;
use crate::types::field::{
    CollectionOrder, HandleKinds, HeldHandle, HeldStep, Ty, holds_records, list_of, spell_held_steps, spell_type, strip_absent,
    unbranded,
};
use crate::types::position::{LocalNode, PlaneType, Position, ReturnShape, describe_position};

/// What a plugin call's arguments are held to: the types it declares, by
/// name, the inputs it takes by position (`positional_params`), and the
/// record type its settings record is held to (`settings_type`).
pub struct PluginArgTypes<'a> {
    pub declared: Option<&'a movement_parser::catalog::types::JsMap<SchemaFieldType>>,
    pub positional: Vec<String>,
    pub settings: Ty,
}

impl<'a> PluginArgTypes<'a> {
    /// What `spec`'s arguments are held to where it is called at `site`.
    pub fn of(spec: Option<&'a PluginSpec>, site: PluginCallSite) -> PluginArgTypes<'a> {
        let declared = spec.and_then(|s| s.arg_types.as_ref());
        let positional: Vec<String> = spec.map(|s| s.positional_params(site).into_iter().map(str::to_string).collect()).unwrap_or_default();
        let settings = settings_type(declared, &positional);
        PluginArgTypes { declared, positional, settings }
    }

    /// The type the input `name` declares, and where a call writes it.
    pub fn input(&self, name: &str) -> (Option<&'a SchemaFieldType>, PluginArgPlace) {
        (self.declared.and_then(|d| d.0.get(name)), PluginArgPlace::of(&self.positional, name))
    }
}

/// The settings record a plugin takes after its inputs by position: each
/// input it declares a type for and does not take by position is a member
/// that may be left out, as `k?: T` is in a function's record parameter
/// (`function f(o: <{ k?: T }>)`), so a value that may be absent fits it.
fn settings_type(declared: Option<&movement_parser::catalog::types::JsMap<SchemaFieldType>>, positional: &[String]) -> Ty {
    let members: movement_parser::catalog::types::JsMap<Option<Ty>> = declared
        .into_iter()
        .flat_map(|declared| declared.0.iter())
        .filter(|(name, _)| !positional.iter().any(|p| p == *name))
        .map(|(name, ty)| (name.clone(), Some(crate::types::field::maybe_absent(Ty::from_schema(ty)))))
        .collect();
    Ty::Dict { of: std::rc::Rc::new(Ty::Json), shape: Some(std::rc::Rc::new(members)) }
}

/// An argument of a plugin called inside an expression (a listen's filter,
/// a wait's WHERE), as the typing found it: the checker holds it to what
/// the plugin declares where the typing is done (`judge_plugin_args`).
#[derive(Debug, Clone)]
pub(crate) struct PendingPluginArg {
    callee: String,
    spec: std::rc::Rc<PluginSpec>,
    name: String,
    value: Option<Ty>,
    may_hold: Option<Ty>,
    written: Expression,
    seed: crate::types::infer::TypingSeed,
}

/// The plugin arguments a typing found (`PendingPluginArg`). Each is held
/// to what its plugin declares (`judge_plugin_args`), or dropped by a typing
/// that says why it checks none (`Typing::drop_plugin_args`). Dropped any
/// other way, a debug build fails: an argument no walk drained would go
/// unchecked, and say nothing.
#[derive(Debug, Default)]
pub(crate) struct PendingPluginArgs(Vec<PendingPluginArg>);

impl PendingPluginArgs {
    fn push(&mut self, arg: PendingPluginArg) {
        self.0.push(arg);
    }

    /// Every argument found, for the checker to judge.
    pub(crate) fn drain(&mut self) -> Vec<PendingPluginArg> {
        std::mem::take(&mut self.0)
    }
}

impl Drop for PendingPluginArgs {
    fn drop(&mut self) {
        debug_assert!(self.0.is_empty() || std::thread::panicking(), "a typing dropped plugin arguments it never judged: {:?}", self.0.iter().map(|arg| &arg.callee).collect::<Vec<_>>());
    }
}

/// Where a plugin's input is written in a call: at a position (counted from
/// zero), or as a member of its settings record, which has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginArgPlace {
    Position(usize),
    Setting,
}

impl PluginArgPlace {
    /// The place of the input `name`, among the inputs taken by position.
    pub fn of<S: AsRef<str>>(positional: &[S], name: &str) -> PluginArgPlace {
        positional.iter().position(|p| p.as_ref() == name).map_or(PluginArgPlace::Setting, PluginArgPlace::Position)
    }
}

/// A plugin's input as the one fit names it: as a function's argument is
/// named, with a member of the settings record placed there.
pub(crate) fn plugin_taker(callee: &str, name: &str, place: PluginArgPlace) -> crate::families::plain_text::Taker {
    let after = match place {
        PluginArgPlace::Position(index) => format!(" for '{name}' (argument {})", index + 1),
        PluginArgPlace::Setting => format!(" for '{name}' (in its settings)"),
    };
    crate::families::plain_text::Taker {
        takes: format!("'{callee}' expects"),
        after,
        written: None,
        place: crate::families::plain_text::Place::Argument,
        remedy: crate::binding_types::absence_remedy(None),
    }
}

/// The settings record of a plugin's call as the one fit names it: as a
/// function's record parameter is named, placed in the call's settings.
fn settings_taker(member: &crate::families::plain_text::Taker) -> crate::families::plain_text::Taker {
    crate::families::plain_text::Taker { after: " (in its settings)".to_string(), takes: member.takes.clone(), written: None, place: member.place, remedy: member.remedy.clone() }
}

/// The record a plugin's output describes: what it found, field by field.
fn found(callee: &str, fields: &movement_parser::catalog::types::JsMap<SchemaFieldType>) -> Position {
    Position::Local(LocalNode {
        label: format!("what '{callee}' found"),
        reads: fields.0.iter().map(|(name, ty)| (name.clone(), Some(Ty::from_schema(ty)))).collect(),
        edges: None,
        run_built: None,
        extracted: None,
    })
}

/// The record a plugin answers, or none (`{ … } | null`): its fields as a
/// value, as TypeScript's `T | undefined` of a plain object type, since it
/// has no identity to walk from.
fn answered_or_none(callee: &str, fields: &movement_parser::catalog::types::JsMap<SchemaFieldType>) -> Ty {
    crate::types::field::maybe_absent(Ty::HeldRecord(std::rc::Rc::new(crate::types::field::HeldRecord { position: found(callee, fields), live_edge: None })))
}

/// A plugin called inside an expression, which only a listen's filter and a
/// wait's WHERE admit (`team.isMember(m.Email)`): each argument fills the
/// parameter at its place and is held to its declared type by the routine
/// a plain call's argument meets, once the typing is done
/// (`judge_plugin_args`); the call's value is the output the plugin declares.
pub fn type_plugin_call(typing: &mut crate::types::infer::Typing, (callee, spec): (&str, &PluginSpec), (args, operands): (&[Expression], &[Option<Ty>]), position: Option<&Position>) -> Option<Ty> {
    let site = PluginCallSite::Expression;
    let params = spec.positional_params(site);
    if let ([written], [ty]) = (args, operands) {
        let members = typing.lone_record_written(written);
        if let Some(message) = record_for_positions(callee, (spec, site), &LoneArg { written, ty: ty.as_ref(), members: members.as_deref() }) {
            typing.report(codes::THROUGH_ARG_MISSING, message);
            return plugin_output_type(callee, spec);
        }
    }
    if let Some(problem) = spec.count_problem(site, (operands.len(), false, &[])) {
        let code = match problem.count {
            PluginCount::TooFew { .. } => codes::THROUGH_ARG_MISSING,
            PluginCount::TooMany => codes::THROUGH_BAD_ARG,
        };
        typing.report(code, spec.count_message(callee, site, &problem));
    }
    let shared = std::rc::Rc::new(spec.clone());
    for ((param, value), arg) in params.iter().zip(operands).zip(args) {
        let pending = PendingPluginArg {
            callee: callee.to_string(),
            spec: shared.clone(),
            name: (*param).to_string(),
            value: value.clone(),
            may_hold: typing.may_hold_type(arg),
            written: arg.clone(),
            seed: typing.seed(position),
        };
        typing.plugin_args.push(pending);
    }
    plugin_output_type(callee, spec)
}

/// The value a plugin called inside an expression hands back: the output it declares.
fn plugin_output_type(callee: &str, spec: &PluginSpec) -> Option<Ty> {
    match spec.output.as_ref()? {
        PluginOutput::Value { type_ } => Some(Ty::from_schema(type_)),
        PluginOutput::Record { fields, maybe_absent: false } => Some(Ty::record(Some(found(callee, fields)))),
        PluginOutput::Record { fields, maybe_absent: true } => Some(answered_or_none(callee, fields)),
        PluginOutput::Records { fields } => Some(list_of(Ty::record(Some(found(callee, fields))), CollectionOrder::Ordered)),
    }
}

impl Checker<'_> {
    /// The plugin a callable symbol names, by its catalog name.
    pub fn plugin_spec_of(&self, id: SymbolId, written: &str) -> Option<PluginSpec> {
        let symbol = self.scopes.symbol(id);
        self.plain_plugin_spec(symbol.imported_name.as_deref().unwrap_or(written))
    }

    /// `plainPluginSpec`: a plugin as a plain call of it reads it under this
    /// program's pin (`PluginSpec::under`); a stage reads the catalog's spec
    /// as it is.
    pub fn plain_plugin_spec(&self, name: &str) -> Option<PluginSpec> {
        self.catalog.plugin(name).map(|spec| spec.as_called())
    }

    /// `checkPluginApplication`: a plugin's call, and the value it hands back.
    pub fn check_plugin_application(&mut self, call: &CallStatement, id: SymbolId, scope: crate::scope::ScopeId) -> ReturnShape {
        let spec = self.plugin_spec_of(id, &call.callee);
        if let Some(effects) = spec.as_ref().and_then(|s| s.effects.as_ref()) {
            self.absorb_suspend(effects.suspend == Some(true));
        }
        // A plugin's arguments are positional, bound to its parameters
        // before this reads them (`bind_plugin_call`).
        let supplied: HashSet<&str> = call.args.iter().filter_map(CallArg::name).collect();
        let stage_only = self.refuse_plain_plugin_call(call, spec.as_ref(), &supplied);
        let types = PluginArgTypes::of(spec.as_ref(), PluginCallSite::Plain);
        for arg in &call.args {
            let Some(name) = arg.name() else { continue };
            self.report_plugin_bad_arg(&call.callee, spec.as_ref(), name, crate::families::calls::call_arg_span(arg), true);
            self.report_plugin_arg_type(&call.callee, &types, arg, scope);
        }
        let Some(spec) = spec else { return ReturnShape::default() };
        if stage_only || spec.output.is_none() {
            return ReturnShape::default();
        }
        let Some(output) = spec.output.as_ref() else { return ReturnShape::default() };
        let plane = match output {
            PluginOutput::Value { type_ } => PlaneType { field: Some(Ty::from_schema(type_)), pos: None },
            PluginOutput::Record { fields, maybe_absent: false } => PlaneType { pos: Some(Box::new(found(&call.callee, fields))), field: None },
            // A record that may be none is a value that may be absent, read
            // with `?.` until it is tested.
            PluginOutput::Record { fields, maybe_absent: true } => PlaneType { field: Some(answered_or_none(&call.callee, fields)), pos: None },
            // One record per thing found, in the order the plugin found them.
            PluginOutput::Records { fields } => {
                PlaneType { field: Some(list_of(Ty::record(Some(found(&call.callee, fields))), CollectionOrder::Ordered)), pos: None }
            }
        };
        ReturnShape { returns: true, plane, may_hold: None }
    }

    /// `bindPluginCall`: a plugin's call with arguments by position, each
    /// misfit and a wrong count of arguments reported; `None` where there is
    /// nothing to bind. A call still written with named arguments leaves the
    /// plugin's order for the parser's finding's fix.
    pub fn bind_plugin_call(&mut self, call: &CallStatement, scope: crate::scope::ScopeId) -> Option<CallStatement> {
        let callee = call.callee.clone();
        let crate::scope::Resolution::Found(id) = self.scopes.resolve(scope, &callee) else { return None };
        if self.scopes.symbol(id).kind != crate::scope::SymbolKind::Plugin {
            return None;
        }
        let spec = self.plugin_spec_of(id, &call.callee)?;
        let named_first = call.args.first().filter(|first| first.name().is_some());
        if let Some(first) = named_first {
            let at = first.span().start;
            self.named_orders.insert((at.line, at.col), plugin_arg_order(&spec, PluginCallSite::Plain));
        }
        if self.report_record_for_positions(call, &spec, scope) {
            return None;
        }
        let bound = spec.bind_args(PluginCallSite::Plain, &call.args);
        if named_first.is_none() {
            for misfit in &bound.misfits {
                self.report(codes::THROUGH_BAD_ARG, misfit.message(&call.callee), misfit.span());
            }
        }
        if let Some(problem) = &bound.count {
            self.report_plugin_count(&call.callee, (&spec, PluginCallSite::Plain), problem, call.span);
        }
        (!call.args.is_empty() && named_first.is_none()).then(|| CallStatement { args: bound.args, ..call.clone() })
    }

    /// A wrong count of a plugin's arguments, where the one judgement
    /// (`PluginSpec::count_problem`) found it: a function's arity, worded as a
    /// function's is, then what only a plugin has. A too many one is at the
    /// first argument past them.
    pub(crate) fn report_plugin_count(&mut self, callee: &str, (spec, site): (&PluginSpec, PluginCallSite), problem: &PluginCountProblem, call_span: Span) {
        let (code, span) = match problem.count {
            PluginCount::TooFew { .. } => (codes::THROUGH_ARG_MISSING, call_span),
            PluginCount::TooMany => (codes::THROUGH_BAD_ARG, problem.at.unwrap_or(call_span)),
        };
        self.report(code, spec.count_message(callee, site, problem), span);
    }

    /// `record_for_positions` for a plain call: its one argument written by
    /// position, read and typed where it is written. Whether it fired.
    fn report_record_for_positions(&mut self, call: &CallStatement, spec: &PluginSpec, scope: crate::scope::ScopeId) -> bool {
        let [CallArg::Expr { name: None, expr }] = call.args.as_slice() else { return false };
        self.report_lone_record(&call.callee, (spec, PluginCallSite::Plain), (expr, scope), call.span)
    }

    /// `record_for_positions` for the one argument written in `slot`,
    /// reported at `span`. Whether it fired.
    pub(crate) fn report_lone_record(&mut self, callee: &str, (spec, site): (&PluginSpec, PluginCallSite), (slot, scope): (&movement_parser::ast::ExprSlot, crate::scope::ScopeId), span: Span) -> bool {
        let Some(written) = self.slot_expression(slot, scope) else { return false };
        let ty = {
            let env = self.typing_env(scope);
            crate::types::Typing::new(&env, slot.span).infer(&written)
        };
        let members = movement_parser::catalog::plugin_args::record_member_texts(&slot.raw);
        let lone = LoneArg { written: &written, ty: ty.as_ref(), members: members.as_deref() };
        let Some(message) = record_for_positions(callee, (spec, site), &lone) else { return false };
        self.report(codes::THROUGH_ARG_MISSING, message, span);
        true
    }

    /// `refusePlainPluginCall`: whether this plugin can only run as an
    /// extraction stage, reporting why. There is no stage: the extraction
    /// keyword is retired, so every plugin is an ordinary call, and one that
    /// has not declared what it does or hands back is called all the same
    /// (its row partial, its value unknown).
    fn refuse_plain_plugin_call(&mut self, call: &CallStatement, spec: Option<&PluginSpec>, supplied: &HashSet<&str>) -> bool {
        let Some(spec) = spec else { return false };
        let callee = &call.callee;
        let stage = format!("write it in a 'through [ … ]' (`extract from [ … ] through [{callee}] {{ … }}`)");
        if spec.fed_by_extraction == Some(true) {
            self.report(
                codes::PLUGIN_FED_BY_EXTRACTION,
                format!("'{callee}' runs on what an extraction gives it and takes nothing of its own, so it only makes sense as a stage of one — {stage}."),
                call.span,
            );
            return true;
        }
        let unfed: Vec<&str> = spec.fed_args.iter().flatten().filter(|fed| fed.required == Some(true) && !supplied.contains(fed.name.as_str())).map(|fed| fed.name.as_str()).collect();
        if !unfed.is_empty() {
            let one = unfed.len() == 1;
            let listed = unfed.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", ");
            let missing = format!("'{callee}' is missing {} {listed}", if one { "the argument" } else { "the arguments" });
            let message = format!("{missing} — a plugin's inputs are its arguments, by position (`{callee}({})`).", unfed.join(", "));
            self.report(codes::PLUGIN_FED_BY_EXTRACTION, message, call.span);
            return true;
        }
        false
    }

    /// `reportPluginBadArg`: an argument the plugin's registry entry does not
    /// list. A plain call also takes the arguments a stage is fed.
    pub fn report_plugin_bad_arg(&mut self, name: &str, spec: Option<&PluginSpec>, arg: &str, span: Span, plain: bool) {
        let Some(spec) = spec else { return };
        if spec.args.iter().any(|a| a == arg) {
            return;
        }
        let fed: Vec<&str> = spec.fed_args.iter().flatten().map(|f| f.name.as_str()).collect();
        if plain && fed.contains(&arg) {
            return;
        }
        let mut accepted: Vec<&str> = spec.args.iter().map(String::as_str).collect();
        if plain {
            accepted.extend(fed);
        }
        let list = if accepted.is_empty() { String::new() } else { format!(" — it accepts: {}", accepted.join(", ")) };
        self.report(codes::THROUGH_BAD_ARG, format!("'{name}' does not accept an argument '{arg}'{list}"), span);
    }

    /// `reportPluginArgType`: an argument that is not an expression, against
    /// what the plugin declares it takes (an expression is held where the
    /// argument is checked).
    fn report_plugin_arg_type(&mut self, callee: &str, types: &PluginArgTypes, arg: &CallArg, scope: crate::scope::ScopeId) {
        let name = arg.name().unwrap_or("");
        let (declared, _) = types.input(name);
        match arg {
            CallArg::Expr { .. } | CallArg::Closure { .. } | CallArg::Type { .. } => {}
            CallArg::Call { call, .. } => {
                match self.read_call_recorded(call, scope) {
                    crate::families::calls::CallReading::Value(_) => {}
                    crate::families::calls::CallReading::Refused { code, message, span } => self.report(code, message, span),
                    _ => {
                        // A function's call: it runs, and its value is the
                        // argument — a value bound, as `boundCallShape` reads it.
                        let shape = self.check_call(call, scope);
                        self.note_bound_self_call(&call.callee, call.span, scope);
                        if self.plugin_without_output(&call.callee, scope) {
                            self.report_plugin_hands_back_nothing(&call.callee, call.span);
                        } else if self.callee_returns(&call.callee, scope) == Some(false) {
                            self.report_call_returns_nothing(&call.callee, call.span);
                        }
                        let record = shape.plane.pos.as_deref().cloned().or_else(|| crate::types::field::record_in(shape.plane.field.as_ref()).flatten());
                        let value = shape.plane.field.clone().or_else(|| shape.plane.pos.as_deref().map(|p| Ty::record(Some(p.clone()))));
                        self.check_plugin_arg_value(PluginArg { callee, types, name, record: record.as_ref(), value: value.as_ref(), held: None, may_hold: None, written: None, call: Some(&call.callee), span: call.span });
                    }
                }
            }
            CallArg::Node { node, .. } => {
                if is_structured_or_open(declared) {
                    let synthesised = self.check_node_literal(node, scope);
                    let value = synthesised.clone().map(|p| Ty::record(Some(p)));
                    self.check_plugin_arg_value(PluginArg { callee, types, name, record: synthesised.as_ref(), value: value.as_ref(), held: None, may_hold: None, written: None, call: None, span: node.span });
                    return;
                }
                self.refuse_plugin_record_in_place(callee, declared, arg);
            }
            CallArg::Write { .. } => self.refuse_plugin_record_in_place(callee, declared, arg),
        }
    }

    /// `checkPluginArgValue`: a plugin argument's value against its declared type.
    pub fn check_plugin_arg_value(&mut self, arg: PluginArg) {
        let PluginArg { callee, types, name, record, value, held, may_hold, written, call, span } = arg;
        let (declared, place) = types.input(name);
        // Where a plugin takes a record at all (structured data, or no
        // declared type), it takes it as the WHOLE argument and is handed its
        // fields. A record anywhere inside that value reaches the plugin as
        // the engine's own description of it; so does a file anywhere in it.
        if is_structured_or_open(declared) {
            if let Some(held) = held.as_ref().filter(|h| !h.steps.is_empty() || h.is_file()) {
                self.report(codes::CALL_ARG_TYPE, handle_in_plugin_arg_message(callee, name, held), span);
                return;
            }
            // The whole argument a record is handed its fields, all at once:
            // none may be a file, and a record whose fields are read from its
            // system one at a time has none to hand.
            let whole = held.or_else(|| record.map(|r| HeldHandle { steps: Vec::new(), handle: Ty::record(Some(r.clone())), may: false }));
            let purpose = format!("hands it to '{callee}' as '{name}', which takes every field (line {})", span.start.line);
            let Some(problem) = whole.and_then(|whole| self.record_as_fields_problem(whole, &purpose)) else { return };
            if problem.is_file() {
                self.report(codes::CALL_ARG_TYPE, handle_in_plugin_arg_message(callee, name, &problem), span);
                return;
            }
            let Ty::Record(Some(position)) = strip_absent(&problem.handle) else { return };
            self.report(
                codes::CALL_ARG_TYPE,
                format!(
                    "'{callee}' takes every field of the record it is given as '{name}', and this {} {}, whose fields are read from its system one at a time. Pass a dict of the fields it needs ('{name}: {{ name: r.name, … }}')",
                    if problem.may { "may be" } else { "is" },
                    describe_position(position)
                ),
                span,
            );
            return;
        }
        let Some(declared) = declared else { return };
        if record.is_some() || value.is_some_and(|v| holds_records(Some(strip_absent(v)))) {
            self.report(
                codes::CALL_ARG_TYPE,
                format!(
                    "'{callee}' takes {} for '{name}', and this is a record — pass one of its fields ('{name}: r.website')",
                    spell_type(&Ty::from_schema(declared))
                ),
                span,
            );
            return;
        }
        // A declared value type takes what it holds and nothing else of the
        // engine's: a text argument no file and no record, at any depth or in
        // any arm; a file argument a file as the whole value, never one
        // inside a map or a list.
        let declared_ty = Ty::from_schema(declared);
        let declared_base = unbranded(&declared_ty);
        if matches!(strip_absent(&declared_base), Ty::Text)
            && held.is_none()
            && let Some((dict, may)) = value.and_then(|v| record_value_in(v).map(|d| (d, false))).or_else(|| may_hold.and_then(record_value_in).map(|d| (d, true)))
        {
            self.refuse_record_value_for_text(callee, name, dict, may, span);
            return;
        }
        let misplaced = held.or_else(|| if matches!(strip_absent(&declared_base), Ty::File) { file_below_whole(may_hold.or(value)) } else { None });
        if let Some(misplaced) = misplaced {
            self.report(codes::CALL_ARG_TYPE, handle_in_typed_plugin_arg_message(callee, name, &declared_ty, &misplaced), span);
            return;
        }
        // The value itself against the declared type, by the check a
        // function's argument is held to: an input by position as an
        // argument, a member of the settings record as a member of a
        // function's record parameter.
        let taker = plugin_taker(callee, name, place);
        if place == PluginArgPlace::Setting {
            self.fit_setting(&types.settings, (name, value, may_hold), written, (&taker, span));
            return;
        }
        let handing = crate::families::fit::Handing { value: value.cloned(), may_hold, written, this: taker.this().into(), call: call.map(str::to_string), span };
        self.fit_value(handing, &declared_ty, &taker);
    }

    /// A member of a plugin's settings record, held to the settings record
    /// type as a member of a record argument is held to its parameter's
    /// type: the record handed is the one member, as written.
    fn fit_setting(&mut self, settings: &Ty, (name, value, may_hold): (&str, Option<&Ty>, Option<&Ty>), written: Option<Writing<'_>>, (taker, span): (&crate::families::plain_text::Taker, Span)) {
        let one = |member: Option<Ty>| Ty::Dict { of: std::rc::Rc::new(member.clone().unwrap_or(Ty::Json)), shape: Some(std::rc::Rc::new(std::iter::once((name.to_string(), member)).collect())) };
        let may_hold = may_hold.map(|held| one(Some(held.clone())));
        let record = written.and_then(|written| {
            let (scope, at, seed) = match written {
                Writing::Slot(slot, scope) => (scope, slot.span, None),
                Writing::Parsed(parsed) => (parsed.scope, parsed.at, parsed.seed.clone()),
            };
            let e = match written {
                Writing::Slot(slot, scope) => self.slot_expression(slot, scope)?,
                Writing::Parsed(parsed) => parsed.e.clone(),
            };
            let entries = vec![movement_parser::lowering::expression::ObjectMember::Entry { key: name.to_string(), value: e }];
            Some(ParsedValue { e: Expression::Object { entries }, raw: format!("{{ {name}: {} }}", written.raw()), scope, at, seed })
        });
        let handing = crate::families::fit::Handing { value: Some(one(value.cloned())), may_hold: may_hold.as_ref(), written: record.as_ref().map(Writing::Parsed), this: taker.this().into(), call: None, span };
        self.fit_value(handing, settings, &settings_taker(taker));
    }

    /// The plugin arguments a typing found inside an expression written in
    /// `scope` (`PendingPluginArg`), each held to what its plugin declares
    /// as a plain call's argument is.
    pub(crate) fn judge_plugin_args(&mut self, pending: Vec<PendingPluginArg>, scope: crate::scope::ScopeId, span: Span) {
        for arg in pending {
            let PendingPluginArg { callee, spec, name, value, may_hold, written, seed } = arg;
            let types = PluginArgTypes::of(Some(&*spec), PluginCallSite::Plain);
            let raw = crate::families::filter_split::spell(&written, seed.hop_alias());
            let parsed = ParsedValue { e: written, raw, scope, at: span, seed: Some(seed) };
            let arg = PluginArg { callee: &callee, types: &types, name: &name, record: None, value: value.as_ref(), held: None, may_hold: may_hold.as_ref(), written: Some(Writing::Parsed(&parsed)), call: None, span };
            self.check_plugin_arg_value(arg);
        }
    }

    /// `refuseRecordValueForText`: a record value (`{ … }`) that is, or may
    /// be, handed to a plugin's text input, as TypeScript refuses an object
    /// for a `string`. Refused.
    fn refuse_record_value_for_text(&mut self, callee: &str, name: &str, dict: &Ty, may: bool, span: Span) {
        let message = format!(
            "'{callee}' takes text for '{name}', and this {} {} — a record, not text, as in TypeScript. Pass the text it should read: one of its fields ('{name}: r.name'), or the text built from them",
            if may { "may be" } else { "is" },
            spell_type(dict)
        );
        self.report(codes::CALL_ARG_MAYBE_RECORD, message, span);
    }

    /// `recordAsFieldsProblem`, with this file's declarations as the ones
    /// whose fields are in hand.
    fn record_as_fields_problem(&self, held: HeldHandle, purpose: &str) -> Option<HeldHandle> {
        record_as_fields_problem(held, purpose, &|symbol| self.nodes.is_local(symbol))
    }

    /// `holdsFieldsInHand` with the declared shapes' graphs told apart from a
    /// system's: a declared node's fields are the program's own.
    pub fn holds_fields_in_hand(&self, position: &Position) -> bool {
        holds_fields_in_hand_given(position, &|symbol| self.nodes.is_local(symbol))
    }

    /// `refusePluginRecordInPlace`: a write, or a node literal where a plain
    /// value is taken, written in place as a plugin argument.
    fn refuse_plugin_record_in_place(&mut self, callee: &str, declared: Option<&SchemaFieldType>, arg: &CallArg) {
        let name = arg.name().unwrap_or("");
        let takes = match declared {
            None => "a value".to_string(),
            Some(d) if is_json(d) => "structured data".to_string(),
            Some(d) => spell_type(&Ty::from_schema(d)),
        };
        let is_write = matches!(arg, CallArg::Write { .. });
        let what = if is_write { "a write" } else { "a 'node { … }' literal" };
        let repair = if is_write {
            let whole = if is_structured_or_open(declared) { format!("'{name}: r' or ") } else { String::new() };
            format!("Run the write first ('r = write …') and pass {whole}one of its fields ('{name}: r.name')")
        } else {
            format!("Pass one of the values it would hold ('{name}: …')")
        };
        self.report(
            codes::CALL_ARG_TYPE,
            format!("'{callee}' takes {takes} for '{name}', and this is {what} written in place — a record, and a plugin's arguments are values. {repair}"),
            crate::families::calls::call_arg_span(arg),
        );
    }
}

/// A plugin's parameters as a call passes them: by position,
/// then the names its settings record takes.
pub fn plugin_arg_order(spec: &PluginSpec, site: PluginCallSite) -> crate::families::typed_spelling::ArgOrder {
    let positional: Vec<String> = spec.positional_params(site).into_iter().map(str::to_string).collect();
    let fed = spec.fed_args.iter().flatten().map(|f| &f.name).filter(|_| site == PluginCallSite::Plain);
    let settings = spec.args.iter().chain(fed).filter(|a| !positional.contains(a)).cloned().collect();
    crate::families::typed_spelling::ArgOrder { positional, settings: Some(settings) }
}

fn is_json(declared: &SchemaFieldType) -> bool {
    matches!(Ty::from_schema(declared), Ty::Json)
}

/// A plugin argument's value, as `checkPluginArgValue` judges it.
pub struct PluginArg<'a> {
    pub callee: &'a str,
    /// What the plugin's inputs are held to; the input is `name`.
    pub types: &'a PluginArgTypes<'a>,
    pub name: &'a str,
    pub record: Option<&'a Position>,
    pub value: Option<&'a Ty>,
    /// The record or file the value holds that the declared type does not take.
    pub held: Option<HeldHandle>,
    /// What the value may turn out to be, arm by arm.
    pub may_hold: Option<&'a Ty>,
    /// The value as an author wrote it, with the scope it is written in.
    pub(crate) written: Option<Writing<'a>>,
    /// The function a call written as the argument is, for a message to name.
    pub call: Option<&'a str>,
    pub span: Span,
}

/// `pluginArgSlotOptions`: for a declared value type, the engine objects that
/// type takes are passed over; structured data (or no declared type) finds
/// every object, the record handed whole included.
pub fn plugin_arg_held_takes(declared: Option<&SchemaFieldType>) -> HandleKinds {
    match declared.filter(|d| !is_json(d)) {
        None => HandleKinds::default(),
        Some(declared) => HandleKinds::taken_by(Some(&Ty::from_schema(declared))),
    }
}

/// `handleInPluginArgMessage`.
fn handle_in_plugin_arg_message(callee: &str, name: &str, held: &HeldHandle) -> String {
    let said = format!(
        "'{callee}' takes structured data for '{name}', and '{name}{}' {} {}",
        spell_held_steps(&held.steps),
        if held.may { "may be" } else { "is" },
        spell_type(&held.handle)
    );
    if held.is_file() {
        let at = if held.steps.is_empty() { repair_at(Some(name), None, "READ(f)") } else { repair_at(None, Some(held), "READ(f)") };
        return format!("{said} — a file, not a value. A file goes to a plugin only as an argument it takes a file for; inside a value, put its text in its place ({at}).");
    }
    format!(
        "{said} — a record, not a value. A record goes to a plugin only as the whole argument ('{name}: r', which hands it the record's fields); inside a value, write a field off it ({}).",
        repair_at(None, Some(held), "r.`Name`")
    )
}

/// `handleInTypedPluginArgMessage`: a declared value type's argument holding
/// a record or a file the type does not take, where it sits.
fn handle_in_typed_plugin_arg_message(callee: &str, name: &str, declared: &Ty, held: &HeldHandle) -> String {
    let direct = held.steps.is_empty();
    let where_ = if direct { "this".to_string() } else { format!("'{name}{}'", spell_held_steps(&held.steps)) };
    let said = format!("'{callee}' takes {} for '{name}', and {where_} {} {}", spell_type(declared), if held.may { "may be" } else { "is" }, spell_type(&held.handle));
    let at = |repair: &str| if direct { repair_at(Some(name), None, repair) } else { repair_at(None, Some(held), repair) };
    if held.is_file() {
        let as_whole = if matches!(strip_absent(declared), Ty::File) { format!("hand it over as the whole argument ('{name}: f'), or ") } else { String::new() };
        return format!("{said} — a file, not a value. A file goes to a plugin only as an argument it takes a file for; {as_whole}put its text in its place ({}).", at("READ(f)"));
    }
    format!("{said} — a record, not a value. Pass one of its fields ({}).", at("r.`Name`"))
}

/// `repairAt`: a repair, placed under the key the engine object sat at where
/// there is one (or under the argument's own name).
fn repair_at(name: Option<&str>, held: Option<&HeldHandle>, repair: &str) -> String {
    let place = name.map(str::to_string).or_else(|| match held.and_then(|h| h.steps.last()) {
        Some(HeldStep::Key(key)) => Some(key.clone()),
        _ => None,
    });
    match place {
        Some(place) => format!("'{place}: {repair}'"),
        None => format!("'{repair}'"),
    }
}

/// `fileBelowWhole`: a file somewhere below the value — under a key, as a
/// member — in any arm; a file that is the whole value (or one arm) is not one.
fn file_below_whole(ty: Option<&Ty>) -> Option<HeldHandle> {
    let ty = ty?;
    match strip_absent(ty) {
        Ty::Union(members) => members.iter().find_map(|member| file_below_whole(Some(member))).map(|held| HeldHandle { may: true, ..held }),
        Ty::File => None,
        _ => crate::types::field::handle_within(Some(ty), &HandleKinds { record: true, file: false }.walk()),
    }
}

/// The one argument of a plugin's call, written by position, as
/// `record_for_positions` reads it: the expression, its type, and each
/// member's text as written where it is a record literal with no spread.
pub(crate) struct LoneArg<'a> {
    pub written: &'a Expression,
    pub ty: Option<&'a Ty>,
    pub members: Option<&'a [(String, String)]>,
}

/// The longest call by position a message shows; a longer one is shown with
/// the inputs' names.
const CALL_SHOWN_AT_MOST: usize = 200;

/// The one judgement, wherever a plugin is called (a statement, inside an
/// expression, a `through [ … ]` stage), of one record handed where a
/// plugin takes several inputs by position and the first takes no record:
/// the call counted as a function's is, then the call by position (no
/// rewrite is offered: an author or an agent writes it). A record written in
/// place, or a value whose type is a record. The message, where it fires;
/// the only one for that call.
pub(crate) fn record_for_positions(callee: &str, (spec, site): (&PluginSpec, PluginCallSite), lone: &LoneArg) -> Option<String> {
    let params = spec.positional_params(site);
    let first = params.first().filter(|_| params.len() > 1)?;
    if takes_a_record(spec.arg_types.as_ref().and_then(|types| types.0.get(*first))) {
        return None;
    }
    let entries = match lone.written {
        Expression::Object { entries } => Some(entries),
        _ if lone.ty.is_some_and(is_a_record) => None,
        _ => return None,
    };
    let by_position = entries.and_then(|entries| values_by_position(&params, entries, lone.members?)).map(|values| format!("{callee}({})", values.join(", ")));
    let written = by_position.filter(|call| call.chars().count() <= CALL_SHOWN_AT_MOST && !call.contains('\n')).unwrap_or_else(|| format!("{callee}({})", params.join(", ")));
    Some(format!("{}, a record — write it by position: {written}", spec.arity_message(callee, site, 1)))
}

/// Each positional input's value as written, in the inputs' order, where the
/// record's keys are exactly those inputs, each once, and it has no spread.
fn values_by_position<'m>(params: &[&str], entries: &[movement_parser::lowering::expression::ObjectMember], members: &'m [(String, String)]) -> Option<Vec<&'m str>> {
    use movement_parser::lowering::expression::ObjectMember;
    let keys: Option<Vec<&str>> = entries.iter().map(|entry| if let ObjectMember::Entry { key, .. } = entry { Some(key.as_str()) } else { None }).collect();
    let keys = keys?;
    let written: Vec<&str> = members.iter().map(|(key, _)| key.as_str()).collect();
    let exact = keys == written && keys.len() == params.len() && params.iter().all(|param| keys.iter().filter(|key| *key == param).count() == 1);
    exact.then(|| params.iter().filter_map(|param| members.iter().find(|(key, _)| key == param).map(|(_, text)| text.as_str())).collect())
}

/// A value whose type is a record: a record value (`{ … }`) or a record of a system.
fn is_a_record(ty: &Ty) -> bool {
    matches!(strip_absent(&unbranded(ty)), Ty::Dict { .. } | Ty::Record(_) | Ty::HeldRecord(_))
}

/// An input that takes a record as its whole argument: structured data, no
/// declared type, or a record type.
fn takes_a_record(declared: Option<&SchemaFieldType>) -> bool {
    declared.is_none_or(|declared| matches!(strip_absent(&unbranded(&Ty::from_schema(declared))), Ty::Json | Ty::Dict { .. }))
}

/// Structured data, or no declared type: the plugin takes a record's fields.
fn is_structured_or_open(declared: Option<&SchemaFieldType>) -> bool {
    declared.is_none_or(is_json)
}

/// `recordAsFieldsProblem`: a record handed over as its fields — a file
/// among them, or a record whose fields its system reads one at a time
/// (the problem); `None` where the program holds them in hand. `is_local`
/// tells a declaration this file wrote.
pub fn record_as_fields_problem(held: HeldHandle, purpose: &str, is_local: &dyn Fn(crate::scope::SymbolId) -> bool) -> Option<HeldHandle> {
    let Ty::Record(Some(position)) = strip_absent(&held.handle) else { return None };
    let walk = crate::types::field::HeldWalk { steps: held.steps.clone(), accepts_record: true, accepts_file: false, inspect: None };
    if let Some(file_field) = crate::types::field::handle_spread_of(Some(&held.handle), &walk) {
        return Some(HeldHandle { may: file_field.may || held.may, ..file_field });
    }
    if holds_fields_in_hand_given(position, is_local) {
        crate::types::position::note_fields_needed(Some(position), || purpose.to_string());
        return None;
    }
    Some(held)
}

/// `holdsFieldsInHand`, a declared node's fields the program's own where
/// `is_local` says this file wrote it.
fn holds_fields_in_hand_given(position: &Position, is_local: &dyn Fn(crate::scope::SymbolId) -> bool) -> bool {
    match position {
        Position::Position(p) => p.instance.declared.is_some_and(is_local),
        Position::Union(u) => u.instance.declared.is_some_and(is_local),
        Position::MaybeEmpty(of) => holds_fields_in_hand_given(of, is_local),
        Position::OneOf(members) => members.iter().all(|member| holds_fields_in_hand_given(member, is_local)),
        _ => crate::types::infer::holds_fields_in_hand(position),
    }
}

/// `recordValueIn`: the record value (`{ … }`) a value is, or one arm of it is.
fn record_value_in(ty: &Ty) -> Option<&Ty> {
    match strip_absent(ty) {
        dict @ Ty::Dict { .. } => Some(dict),
        Ty::Union(arms) => arms.iter().find_map(record_value_in),
        _ => None,
    }
}
