//! A plugin is a function whose body a module provides
//! (`checkPluginApplication`): its declaration read as a function's
//! signature (`plugin_function`), its call checked by the one call check a
//! function's gets. What a plugin adds is what crossing to a module asks of
//! a value (`hold_at_the_wire`): a record handed whole, a file inside a
//! value, a record value for text, a write or a node written in place, a
//! closure. Part of the calls family.

use movement_parser::ast::{CallArg, Span};
use movement_parser::catalog::plugin_args::MemberTexts;
use movement_parser::catalog::types::{FieldType as SchemaFieldType, PluginOutput, PluginSpec};
use movement_parser::lowering::expression::{Expression, ObjectMember};

use crate::checker::Checker;
use crate::codes;
use crate::families::arg_fit::{ArgFit, Handed};
use crate::families::plain_text::Writing;
use crate::scope::SymbolId;
use crate::types::field::{
    CollectionOrder, HandleKinds, HeldHandle, HeldStep, Ty, holds_records, list_of, spell_held_steps, spell_type, strip_absent, unbranded,
};
use crate::types::position::{ClosureOrigin, ClosureParam, ClosureType, LocalNode, PlaneType, Position, ReturnShape, describe_position};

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

/// What calling a plugin hands back: the output it declares; nothing where
/// it declares none (it runs as a statement, for its effects).
fn plugin_returns(callee: &str, spec: &PluginSpec) -> ReturnShape {
    let Some(output) = spec.output.as_ref() else { return ReturnShape::default() };
    let plane = match output {
        PluginOutput::Value { type_ } => PlaneType { field: Some(Ty::from_schema(type_)), pos: None },
        PluginOutput::Record { fields, maybe_absent: false } => PlaneType { pos: Some(Box::new(found(callee, fields))), field: None },
        // A record that may be none is a value that may be absent, read
        // with `?.` until it is tested.
        PluginOutput::Record { fields, maybe_absent: true } => PlaneType { field: Some(answered_or_none(callee, fields)), pos: None },
        // One record per thing found, in the order the plugin found them.
        PluginOutput::Records { fields } => PlaneType { field: Some(list_of(Ty::record(Some(found(callee, fields))), CollectionOrder::Ordered)), pos: None },
    };
    ReturnShape { returns: true, plane, may_hold: None }
}

/// A plugin's declaration read as a function (`PluginSpec::signature`): its
/// required inputs by position, then one optional record of the rest, each
/// key of which may be left out (`options?: <{ k?: T }>`). `callee` is the
/// name it is called by, `name` its catalog name.
pub fn plugin_function(callee: &str, name: &str, spec: &PluginSpec) -> ClosureType {
    let signature = spec.signature();
    let typed = |type_: Option<&SchemaFieldType>| PlaneType { field: type_.map(Ty::from_schema), pos: None };
    let mut params: Vec<ClosureParam> = signature.params.iter().map(|param| ClosureParam::declared(&param.name, typed(param.type_.as_ref()), None, false)).collect();
    if let Some(options) = &signature.options {
        // A key with no declared type is not judged, as a key whose type is not known is not.
        let members = options.members.iter().map(|(key, type_)| (key.clone(), type_.as_ref().map(|t| crate::types::field::maybe_absent(Ty::from_schema(t))))).collect();
        let record = Ty::Dict { of: std::rc::Rc::new(Ty::Json), shape: Some(std::rc::Rc::new(members)) };
        params.push(ClosureParam::declared(&options.name, PlaneType { field: Some(record), pos: None }, None, true));
    }
    let origin = ClosureOrigin::Plugin { name: std::rc::Rc::from(name), effects: spec.effects.clone() };
    ClosureType::new("a closure", params, plugin_returns(callee, spec), origin)
}

/// A plugin called inside an expression (a listen's filter, a wait's WHERE),
/// as the typing found it: the checker holds the call to the plugin's
/// function where the typing is done (`judge_plugin_calls`).
#[derive(Debug, Clone)]
pub(crate) struct PendingPluginCall {
    callee: String,
    args: Vec<PendingArg>,
    /// The members as written of a record literal that is its one argument.
    lone_members: Option<MemberTexts>,
    seed: crate::types::infer::TypingSeed,
}

#[derive(Debug, Clone)]
struct PendingArg {
    written: Expression,
    value: Option<Ty>,
    may_hold: Option<Ty>,
}

/// The plugin calls a typing found (`PendingPluginCall`). Each is held to
/// its plugin's function (`judge_plugin_calls`), or dropped by a typing that
/// says why it checks none (`Typing::drop_plugin_calls`). Dropped any other
/// way, a debug build fails: a call no walk drained would go unchecked, and
/// say nothing.
#[derive(Debug, Default)]
pub(crate) struct PendingPluginCalls(Vec<PendingPluginCall>);

impl PendingPluginCalls {
    fn push(&mut self, call: PendingPluginCall) {
        self.0.push(call);
    }

    /// Every call found, for the checker to judge.
    pub(crate) fn drain(&mut self) -> Vec<PendingPluginCall> {
        std::mem::take(&mut self.0)
    }
}

impl Drop for PendingPluginCalls {
    fn drop(&mut self) {
        debug_assert!(self.0.is_empty() || std::thread::panicking(), "a typing dropped plugin calls it never judged: {:?}", self.0.iter().map(|call| &call.callee).collect::<Vec<_>>());
    }
}

/// A plugin called inside an expression, which only a listen's filter and a
/// wait's WHERE admit (`team.isMember(m.Email)`): the call is judged once the
/// typing is done (`judge_plugin_calls`); its value is what the plugin
/// declares it hands back.
pub fn type_plugin_call(typing: &mut crate::types::infer::Typing, (callee, spec): (&str, &PluginSpec), (args, operands): (&[Expression], &[Option<Ty>]), position: Option<&Position>) -> Option<Ty> {
    let lone_members = match args {
        [only] => typing.lone_record_written(only),
        _ => None,
    };
    let args = args.iter().zip(operands).map(|(written, value)| PendingArg { written: written.clone(), value: value.clone(), may_hold: typing.may_hold_type(written) }).collect();
    typing.plugin_calls.push(PendingPluginCall { callee: callee.to_string(), args, lone_members, seed: typing.seed(position) });
    let returns = plugin_returns(callee, spec);
    returns.plane.field.or_else(|| returns.plane.pos.map(|pos| Ty::record(Some(*pos))))
}

impl Checker<'_> {
    /// The plugin a callable symbol names, by its catalog name.
    pub fn plugin_spec_of(&self, id: SymbolId, written: &str) -> Option<PluginSpec> {
        self.catalog.plugin(self.plugin_name_of(id, written)).map(|spec| spec.as_called())
    }

    pub(crate) fn plugin_name_of<'w>(&'w self, id: SymbolId, written: &'w str) -> &'w str {
        self.scopes.symbol(id).imported_name.as_deref().unwrap_or(written)
    }

    /// The function the plugin symbol `id`, called as `written`, is
    /// (`plugin_function`); `None` where the catalog does not know it.
    pub fn plugin_function(&self, id: SymbolId, written: &str) -> Option<ClosureType> {
        let name = self.plugin_name_of(id, written);
        self.catalog.plugin(name).map(|spec| plugin_function(written, name, spec))
    }

    /// The plugin calls a typing found inside an expression written in
    /// `scope` (`PendingPluginCall`), each checked as a call of its function
    /// is: its count, then each argument against the parameter it binds.
    pub(crate) fn judge_plugin_calls(&mut self, pending: Vec<PendingPluginCall>, scope: crate::scope::ScopeId, span: Span) {
        for call in pending {
            let crate::scope::Resolution::Found(id) = self.scopes.resolve(scope, &call.callee) else { continue };
            let Some(function) = self.plugin_function(id, &call.callee) else { continue };
            let lone = match call.args.as_slice() {
                [only] => Some(LoneArg { written: &only.written, ty: only.value.as_ref(), members: call.lone_members.as_deref() }),
                _ => None,
            };
            if !self.report_arity(&call.callee, &[function.params.as_slice()], (call.args.len(), lone.as_ref()), span) {
                continue;
            }
            self.report_missing_arguments(&call.callee, &function.params, call.args.len(), span);
            for (index, arg) in call.args.into_iter().enumerate() {
                let fit = ArgFit { callee: &call.callee, param: function.params.get(index), index, positional: true, wire: true, fields: None, caller: None };
                let raw = crate::families::filter_split::spell(&arg.written, call.seed.hop_alias());
                let parsed = crate::families::plain_text::ParsedValue { e: arg.written, raw, scope, at: span, seed: Some(call.seed.clone()) };
                let record = crate::types::field::record_in(arg.value.as_ref()).flatten();
                let handed = Handed { record, value: arg.value, may_hold: arg.may_hold, literal: None, call: None };
                self.hold_to_param(&fit, &handed, None, Some(Writing::Parsed(&parsed)), (parsed.raw.trim(), span));
            }
        }
    }

    /// A value handed to a plugin, judged by what can cross to a module and
    /// by the function's fit (`fit`), in the one order: structured data (or
    /// an input with no declared type) is settled at the wire first, and the
    /// fit judges what the wire leaves; a declared value type is judged by the
    /// fit first, as a function's argument is, and the wire then refuses only
    /// what the fit takes but a module cannot read.
    ///
    /// `fit` is handed what the wire sends in place of a record it took
    /// (structured data, or absence where the record may be absent), or
    /// `None` to judge the value as it was handed.
    pub(crate) fn hold_at_the_wire(&mut self, input: WireInput, fit: &mut dyn FnMut(&mut Self, Option<Ty>)) {
        if is_structured_or_open(input.declared) {
            match self.structured_at_the_wire(&input) {
                AtTheWire::Refused => {}
                AtTheWire::Taken => {
                    let may_be_absent = matches!(input.record, Some(Position::MaybeEmpty(_))) || input.value.is_some_and(crate::types::field::may_be_absent);
                    fit(self, Some(if may_be_absent { crate::types::field::maybe_absent(Ty::Json) } else { Ty::Json }));
                }
                AtTheWire::Fit => fit(self, None),
            }
            return;
        }
        let told = self.diagnostics.len();
        fit(self, None);
        if !self.diagnostics[told..].iter().any(crate::diagnostic::Diagnostic::is_error) {
            self.refused_at_the_wire(&input);
        }
    }

    /// Structured data, or an input with no declared type, at the wire: a
    /// record or a file inside the value is refused; a record handed as the
    /// whole value is taken and sent as its fields, unless it holds a file or
    /// its fields are read from its system one at a time. Any other value is
    /// the function's fit's, absence included.
    pub(crate) fn structured_at_the_wire(&mut self, input: &WireInput) -> AtTheWire {
        let WireInput { callee, name, record, span, .. } = *input;
        // Where a plugin takes a record at all, it takes it as the WHOLE
        // argument and is handed its fields. A record anywhere inside that
        // value reaches the plugin as the engine's own description of it; so
        // does a file anywhere in it.
        if let Some(held) = input.held.as_ref().filter(|h| !h.steps.is_empty() || h.is_file()) {
            self.report(codes::CALL_ARG_TYPE, handle_in_plugin_arg_message(callee, name, held), span);
            return AtTheWire::Refused;
        }
        // The whole argument a record is handed its fields, all at once:
        // none may be a file, and a record whose fields are read from its
        // system one at a time has none to hand.
        let Some(whole) = input.held.clone().or_else(|| record.map(|r| HeldHandle { steps: Vec::new(), handle: Ty::record(Some(r.clone())), may: false })) else {
            return AtTheWire::Fit;
        };
        let purpose = format!("hands it to '{callee}' as '{name}', which takes every field (line {})", span.start.line);
        let Some(problem) = self.record_as_fields_problem(whole, &purpose) else { return AtTheWire::Taken };
        if problem.is_file() {
            self.report(codes::CALL_ARG_TYPE, handle_in_plugin_arg_message(callee, name, &problem), span);
            return AtTheWire::Refused;
        }
        let Ty::Record(Some(position)) = strip_absent(&problem.handle) else { return AtTheWire::Taken };
        self.report(
            codes::CALL_ARG_TYPE,
            format!(
                "'{callee}' takes every field of the record it is given as '{name}', and this {} {}, whose fields are read from its system one at a time. Pass a dict of the fields it needs ('{name}: {{ name: r.name, … }}')",
                if problem.may { "may be" } else { "is" },
                describe_position(position)
            ),
            span,
        );
        AtTheWire::Refused
    }

    /// A declared value type at the wire, once the function's fit has taken
    /// the value: what a module cannot read of it is refused, and whether it
    /// was. A record the fit takes for the type (a record below a value, or
    /// a record of a system); a record value (`{ … }`) that a value whose
    /// type is not known may be, where text is taken; a file inside a value,
    /// or below the whole of a file.
    pub(crate) fn refused_at_the_wire(&mut self, input: &WireInput) -> bool {
        let WireInput { callee, name, declared, record, value, may_hold, span, .. } = *input;
        let Some(declared) = declared else { return false };
        if record.is_some() || value.is_some_and(|v| holds_records(Some(strip_absent(v)))) {
            self.report(codes::CALL_ARG_TYPE, format!("'{callee}' takes {} for '{name}', and this is a record — pass one of its fields ('{name}: r.website')", spell_type(declared)), span);
            return true;
        }
        // A declared value type takes what it holds and nothing else of the
        // engine's: a text argument no file and no record, at any depth or in
        // any arm; a file argument a file as the whole value, never one
        // inside a map or a list.
        let declared_base = unbranded(declared);
        if matches!(strip_absent(&declared_base), Ty::Text)
            && input.held.is_none()
            && let Some((dict, may)) = value.and_then(|v| record_value_in(v).map(|d| (d, false))).or_else(|| may_hold.and_then(record_value_in).map(|d| (d, true)))
        {
            self.refuse_record_value_for_text(callee, name, dict, may, span);
            return true;
        }
        let misplaced = input.held.clone().or_else(|| if matches!(strip_absent(&declared_base), Ty::File) { file_below_whole(may_hold.or(value)) } else { None });
        if let Some(misplaced) = misplaced {
            self.report(codes::CALL_ARG_TYPE, handle_in_typed_plugin_arg_message(callee, name, declared, &misplaced), span);
            return true;
        }
        false
    }

    /// The options record handed to a plugin, held member by member to what
    /// can cross to a module, in the order `hold_at_the_wire` holds an
    /// argument: a record written in place by each member as written, any
    /// other value by the members of its type. Members of structured data are
    /// settled at the wire first: one it refused, or a record it took, is no
    /// more the fit's. Then the function's fit judges the rest of the value,
    /// so a member refused at the wire leaves the others told; then each
    /// member of a declared value type that the fit takes meets the wire.
    pub(crate) fn hold_options_at_the_wire(&mut self, fit: &ArgFit, handed: &Handed, written: Option<Writing<'_>>, (raw, span): (&str, Span)) {
        let Some(Ty::Dict { shape: Some(declared), .. }) = fit.param.and_then(|param| param.plane.field.as_ref()).map(strip_absent) else {
            self.fit_handed(fit, handed, written, (raw, span));
            return;
        };
        let member_of = |key: &str| declared.0.get(key).map(|ty| ty.as_ref().map(|ty| strip_absent(ty).clone()));
        let members = match written.and_then(|written| self.written_members(written, &|key| member_of(key).map(|ty| held_takes(ty.as_ref())))) {
            Some(members) => members,
            None => match handed.value.as_ref().map(strip_absent) {
                Some(Ty::Dict { shape: Some(given), .. }) => given
                    .0
                    .iter()
                    .filter_map(|(key, value)| {
                        let takes = held_takes(member_of(key)?.as_ref());
                        let value = value.clone()?;
                        let held = crate::types::field::handle_within(Some(&value), &takes.walk());
                        Some(WrittenMember { key: key.clone(), value: Some(value), may_hold: None, held, span: None })
                    })
                    .collect(),
                _ => Vec::new(),
            },
        };
        let (mut settled, mut typed) = (Vec::new(), Vec::new());
        for member in members {
            let Some(member_ty) = member_of(&member.key) else { continue };
            if !is_structured_or_open(member_ty.as_ref()) {
                typed.push((member, member_ty));
                continue;
            }
            let record = crate::types::field::record_in(member.value.as_ref()).flatten();
            match self.structured_at_the_wire(&member.wire_input(fit.callee, member_ty.as_ref(), record.as_ref(), span)) {
                AtTheWire::Refused | AtTheWire::Taken => settled.push(member.key),
                AtTheWire::Fit => {}
            }
        }
        let (left, parsed) = self.options_without(handed, written, &settled);
        self.fit_handed(fit, &left, parsed.as_ref().map(Writing::Parsed).or(written), (raw, span));
        for (member, member_ty) in typed {
            if member.value.as_ref().zip(member_ty.as_ref()).is_some_and(|(value, declared)| !crate::types::field::field_assignable(value, declared)) {
                continue;
            }
            let record = crate::types::field::record_in(member.value.as_ref()).flatten();
            self.refused_at_the_wire(&member.wire_input(fit.callee, member_ty.as_ref(), record.as_ref(), span));
        }
    }

    /// The options record as the function's fit is handed it once the wire
    /// has settled the members `keys`: each of them stands as left out, which
    /// every key of the options record may be, in its type, in what it may
    /// hold, and where it is
    /// written in place. `None` for the writing where nothing is written in
    /// place to change.
    pub(crate) fn options_without(&self, handed: &Handed, written: Option<Writing<'_>>, keys: &[String]) -> (Handed, Option<crate::families::plain_text::ParsedValue>) {
        let absent = |key: &String, member: &Option<Ty>| if keys.contains(key) { Some(Ty::Absent) } else { member.clone() };
        let without = |value: &Ty| match strip_absent(value) {
            Ty::Dict { of, shape: Some(shape) } => {
                let members = shape.0.iter().map(|(key, member)| (key.clone(), absent(key, member))).collect();
                let dict = Ty::Dict { of: of.clone(), shape: Some(std::rc::Rc::new(members)) };
                if matches!(value, Ty::MaybeAbsent(_)) { crate::types::field::maybe_absent(dict) } else { dict }
            }
            _ => value.clone(),
        };
        let handed = Handed { value: handed.value.as_ref().map(without), may_hold: handed.may_hold.as_ref().map(without), ..handed.clone() };
        let written = written.and_then(|written| {
            let (e, raw, scope, at, seed) = match written {
                Writing::Slot(slot, scope) => (self.slot_expression(slot, scope)?, slot.raw.clone(), scope, slot.span, None),
                Writing::Parsed(parsed) => (parsed.e.clone(), parsed.raw.clone(), parsed.scope, parsed.at, parsed.seed.clone()),
            };
            let Expression::Object { entries } = e else { return None };
            let null = Expression::Static { value: movement_parser::lowering::expression::StaticValue::Null };
            let entries = entries
                .into_iter()
                .map(|entry| match entry {
                    ObjectMember::Entry { key, .. } if keys.contains(&key) => ObjectMember::Entry { key, value: null.clone() },
                    other => other,
                })
                .collect();
            Some(crate::families::plain_text::ParsedValue { e: Expression::Object { entries }, raw, scope, at, seed })
        });
        (handed, written)
    }

    /// Each member of a record literal as written, typed where it is
    /// written, with the record or file it holds that `takes_of` its key
    /// does not take; `None` where the value is not a record literal.
    fn written_members(&self, written: Writing<'_>, takes_of: &dyn Fn(&str) -> Option<HandleKinds>) -> Option<Vec<WrittenMember>> {
        let (e, scope, at, seed, slot) = match written {
            Writing::Slot(slot, scope) => (self.slot_expression(slot, scope)?, scope, slot.span, None, Some(slot)),
            Writing::Parsed(parsed) => (parsed.e.clone(), parsed.scope, parsed.at, parsed.seed.as_ref(), None),
        };
        let Expression::Object { entries } = &e else { return None };
        let spans = slot.map(member_spans).unwrap_or_default();
        let env = self.typing_env(scope);
        let mut typing = crate::types::Typing::seeded(&env, at, seed);
        let mut members = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let ObjectMember::Entry { key, value } = entry else { continue };
            let Some(takes) = takes_of(key) else { continue };
            let ty = typing.infer(value);
            let may_hold = typing.may_hold_type(value);
            let walk = takes.walk();
            let held = typing.handle_held_by(value, &walk).or_else(|| crate::types::field::handle_within(ty.as_ref(), &walk));
            members.push(WrittenMember { key: key.clone(), value: ty, may_hold, held, span: spans.get(index).copied().flatten() });
        }
        // Reads types only: the argument's own check judged what it calls.
        typing.drop_plugin_calls();
        Some(members)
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
    /// value is taken, written in place as a plugin's argument.
    pub(crate) fn refuse_plugin_record_in_place(&mut self, fit: &ArgFit, arg: &CallArg) {
        let name = fit.param.map_or("", |param| param.name.as_str());
        let declared = fit.param.and_then(|param| param.plane.field.as_ref());
        let takes = match declared.map(strip_absent) {
            None => "a value".to_string(),
            Some(Ty::Json) => "structured data".to_string(),
            Some(declared) => spell_type(declared),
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
            format!("'{}' takes {takes} for '{name}', and this is {what} written in place — a record, and a plugin's arguments are values. {repair}", fit.callee),
            crate::families::calls::call_arg_span(arg),
        );
    }
}

/// What crossing to a module made of a value handed to structured data, or
/// to an input with no declared type (`structured_at_the_wire`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AtTheWire {
    Refused,
    /// A record handed as the whole value, sent as its fields.
    Taken,
    /// Nothing at the wire refuses it: the function's fit judges it.
    Fit,
}

/// A member of a record literal as written (`written_members`).
struct WrittenMember {
    key: String,
    value: Option<Ty>,
    may_hold: Option<Ty>,
    held: Option<HeldHandle>,
    span: Option<Span>,
}

impl WrittenMember {
    /// The member as the wire judges it, at its own place where it has one.
    fn wire_input<'a>(&'a self, callee: &'a str, declared: Option<&'a Ty>, record: Option<&'a Position>, span: Span) -> WireInput<'a> {
        WireInput { callee, name: &self.key, declared, record, value: self.value.as_ref(), held: self.held.clone(), may_hold: self.may_hold.as_ref(), span: self.span.unwrap_or(span) }
    }
}

/// A value handed to a plugin, as the wire judges it (`hold_at_the_wire`): for the
/// input `name` of `callee`, which declares `declared` (`None`: no type).
pub(crate) struct WireInput<'a> {
    pub callee: &'a str,
    pub name: &'a str,
    pub declared: Option<&'a Ty>,
    pub record: Option<&'a Position>,
    pub value: Option<&'a Ty>,
    /// The record or file the value holds that the declared type does not take.
    pub held: Option<HeldHandle>,
    /// What the value may turn out to be, arm by arm.
    pub may_hold: Option<&'a Ty>,
    pub span: Span,
}

/// `pluginArgSlotOptions`: for a declared value type, the engine objects that
/// type takes are passed over; structured data (or no declared type) finds
/// every object, the record handed whole included.
pub fn held_takes(declared: Option<&Ty>) -> HandleKinds {
    match declared.filter(|declared| !matches!(strip_absent(declared), Ty::Json)) {
        None => HandleKinds::default(),
        Some(declared) => HandleKinds::taken_by(Some(declared)),
    }
}

/// Where each member of the record literal written in `slot` is written; a
/// spread holds a place too, so the places line up with the members.
fn member_spans(slot: &movement_parser::ast::ExprSlot) -> Vec<Option<Span>> {
    use movement_parser::tree::{MExpr, MapMember};
    let Ok(tree) = movement_parser::expr::parse_expression_raw(&slot.raw) else { return Vec::new() };
    let MExpr::Map { entries, .. } = &tree else { return Vec::new() };
    let src = movement_parser::util::utf16::Utf16::new(&slot.raw);
    entries
        .iter()
        .map(|member| match member {
            MapMember::Entry { value, .. } => {
                let at = value.at();
                Some(Span { start: movement_parser::surface::loc_in(&src, slot.span.start, at.start), end: movement_parser::surface::loc_in(&src, slot.span.start, at.end) })
            }
            MapMember::Spread(_) => None,
        })
        .collect()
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

/// The one argument of a call, written by position, as
/// `record_for_positions` reads it: the expression, its type, and each
/// member's text as written where it is a record literal with no spread.
pub(crate) struct LoneArg<'a> {
    pub written: &'a Expression,
    pub ty: Option<&'a Ty>,
    pub members: Option<&'a [(String, String)]>,
}

/// The longest call by position a message shows; a longer one is shown with
/// the parameters' names.
const CALL_SHOWN_AT_MOST: usize = 200;

/// The tail of the arity message of a call handed one record where it takes
/// several arguments by position and the first takes no record: the call by
/// position (no rewrite is offered: an author or an agent writes it). A
/// record written in place, or a value whose type is a record.
pub(crate) fn record_for_positions(callee: &str, params: &[ClosureParam], lone: &LoneArg) -> Option<String> {
    let required: Vec<&str> = params.iter().filter(|param| !param.optional).map(|param| param.name.as_str()).collect();
    let first = params.first().filter(|_| required.len() > 1)?;
    if takes_a_record(first) {
        return None;
    }
    let entries = match lone.written {
        Expression::Object { entries } => Some(entries),
        _ if lone.ty.is_some_and(is_a_record) => None,
        _ => return None,
    };
    let by_position = entries.and_then(|entries| values_by_position(&required, entries, lone.members?)).map(|values| format!("{callee}({})", values.join(", ")));
    let written = by_position.filter(|call| call.chars().count() <= CALL_SHOWN_AT_MOST && !call.contains('\n')).unwrap_or_else(|| format!("{callee}({})", required.join(", ")));
    Some(format!(", a record — write it by position: {written}"))
}

/// Each positional parameter's value as written, in the parameters' order,
/// where the record's keys are exactly those parameters, each once, and it
/// has no spread.
fn values_by_position<'m>(params: &[&str], entries: &[ObjectMember], members: &'m [(String, String)]) -> Option<Vec<&'m str>> {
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

/// A parameter that takes a record as its whole argument: structured data,
/// no type at all, a record value type, or a record position.
fn takes_a_record(param: &ClosureParam) -> bool {
    if param.plane.pos.is_some() {
        return true;
    }
    param.plane.field.as_ref().is_none_or(|field| matches!(strip_absent(&unbranded(field)), Ty::Json | Ty::Dict { .. }))
}

/// Structured data, or no declared type: the plugin takes a record's fields.
pub(crate) fn is_structured_or_open(declared: Option<&Ty>) -> bool {
    declared.is_none_or(|declared| matches!(strip_absent(declared), Ty::Json))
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
