//! One fit (0.17): a value handed to a declared type at a typed variable, a
//! declared return or an argument is judged here, by one rule per misfit and
//! one wording for each. A place keeps only what is its own: its code and the
//! opening of its message (`Taker`).

use movement_parser::ast::Span;
use movement_parser::catalog::types::JsMap;
use movement_parser::lowering::expression::Expression;
use movement_parser::surface::phrase::spell_word;

use crate::checker::Checker;
use crate::codes;
use crate::families::arg_fit::{RecordMisfit, record_arg_fit};
use crate::diagnostic::Diagnostic;
use crate::families::plain_text::{Meeting, Met, Place, Taker, Writing};
use crate::types::field::{
    Absence, HeldStep, HeldWalk, Ty, absence_misfit, absent_member_misfit, brand_required_message, field_assignable, handle_within, lacks_a_brand, may_be_absent, spell_held_steps, strip_absent, unvouched_for_a_brand, holds_records, mixes_record_with_value, spell_type, tuple_members, union_members, value_of_record, values_beside_record,
};
use crate::types::position::{Position, describe_position, system_difference};

impl Taker {
    /// The code a misfit is refused under here.
    pub(crate) fn code(&self) -> &'static str {
        match self.place {
            Place::Field { .. } => codes::WRITE_FIELD_TYPE,
            Place::Variable => codes::BINDING_TYPE,
            Place::Argument => codes::CALL_ARG_TYPE,
            Place::Return => codes::RETURN_TYPE,
        }
    }

    /// The code a misfit the argument has a code of its own for is refused
    /// under: a value that may be a record (MOV_CALL_ARG_MAYBE_RECORD), or a
    /// node short of the parameter's structure (MOV_NODE_ARG_SHAPE).
    fn own_code(&self, argument: &'static str) -> &'static str {
        if self.place == Place::Argument { argument } else { self.code() }
    }

    /// How a message names the value handed over.
    pub(crate) fn this(&self) -> &'static str {
        match self.place {
            Place::Argument => "this argument",
            Place::Return => "this value",
            Place::Variable | Place::Field { .. } => "this",
        }
    }

    /// The message's opening: the place, and the type it declares (a return
    /// names it as written).
    pub(crate) fn opening(&self, declared: &str) -> String {
        match (&self.place, &self.written) {
            (Place::Return, Some(written)) => format!("{} <{written}>{}", self.takes, self.after),
            _ => format!("{} {declared}{}", self.takes, self.after),
        }
    }

    /// A value of another kind than the declared type: the place, and what
    /// `this` names the value handed over as.
    pub(crate) fn kind_misfit(&self, target: &Ty, this: &str, got: &Ty) -> String {
        format!("{}, but {this} is {}", self.opening(&spell_type(target)), spell_type(got))
    }
}

/// Why a record does not stand where a declared record type asks for one.
pub(crate) enum RecordFit {
    Misfit(RecordMisfit),
    /// The record asked for, but it may be absent where the type may not be.
    Absent(Absence),
}

/// Whether a record stands where a declared record type asks for one: its
/// kind first (`record_arg_fit`, on the present records), then its absence.
pub(crate) fn record_fit(source: &Position, target: &Position) -> Option<Result<(), RecordFit>> {
    let present = |position: &Position| match position {
        Position::MaybeEmpty(of) => (**of).clone(),
        position => position.clone(),
    };
    match record_arg_fit(&present(source), &present(target))? {
        Err(misfit) => Some(Err(RecordFit::Misfit(misfit))),
        Ok(()) => Some(absence_misfit(&value_of_record(source), &value_of_record(target)).map_or(Ok(()), |absence| Err(RecordFit::Absent(absence)))),
    }
}

impl Checker<'_> {
    /// The function a value written as `raw` is the answer of, as the author
    /// wrote it: none where it is no call. A call inside a bigger expression
    /// was bound to a name of the engine's before the check, and is found by
    /// that name.
    pub(crate) fn call_answered(&self, raw: &str) -> Option<String> {
        let bare = raw.trim().trim_matches('`');
        let hoisted = self.nested_call_texts.borrow().get(bare).cloned();
        crate::families::calls::callee_written(hoisted.as_deref().unwrap_or(raw))
    }

    /// A value handed to a declared record type: the record it holds (`held`,
    /// read by `held_record_of`), else its type and what it may hold.
    /// `written` is the value as an author wrote it, for a message to quote.
    pub(crate) fn fit_record_value(&mut self, (held, value, may_hold): (Option<&Position>, Option<&Ty>, Option<&Ty>), target: &Position, taker: &Taker, (written, span): (&str, Span)) {
        let opening = taker.opening(&describe_position(target));
        if let Some(source) = held {
            let Some(Err(misfit)) = record_fit(source, target) else { return };
            let (code, said) = match misfit {
                RecordFit::Misfit(RecordMisfit::Shape(misfit)) => (taker.own_code(codes::NODE_ARG_SHAPE), format!("{opening}, and {misfit}")),
                RecordFit::Misfit(RecordMisfit::Declared { misfit, .. }) => (taker.code(), format!("{opening}, and {misfit}")),
                RecordFit::Absent(absence) => (taker.code(), format!("{opening}, but {}", absence.said_of_call(self.call_answered(written).as_deref(), taker.this(), &taker.remedy))),
                RecordFit::Misfit(RecordMisfit::Position) => (taker.code(), format!("{opening}, but {} is {}{}", taker.this(), describe_position(source), system_difference(source, target))),
            };
            self.report(code, said, span);
            return;
        }
        let mixed = [may_hold, value].into_iter().find(|t| mixes_record_with_value(*t)).flatten();
        let Some(value) = mixed.or(value) else { return };
        // A list of records handed to an argument that takes one record is
        // let through, as it was before 0.17: whether it should be refused is
        // not decided.
        if holds_records(Some(value)) && taker.place == Place::Argument && mixed.is_none() {
            return;
        }
        if mixed.is_some() {
            let mut others: Vec<String> = Vec::new();
            for member in values_beside_record(Some(value)) {
                let described = spell_type(&member);
                if !others.contains(&described) {
                    others.push(described);
                }
            }
            let named = if written.is_empty() { taker.this().to_string() } else { format!("'{written}'") };
            let code = taker.own_code(codes::CALL_ARG_MAYBE_RECORD);
            let said = format!(
                "{opening}, but {named} may be {} — a record or {}, and such a union is no record, as in TypeScript. Narrow it to the record with {} first, handle the case where it is not one, or fill the other arm with a record",
                spell_type(value),
                others.join(" or "),
                spell_word("IS")
            );
            self.report(code, said, span);
            return;
        }
        let said = match absence_misfit(value, &value_of_record(target)) {
            Some(absence) => format!("{opening}, but {}", absence.said_of_call(self.call_answered(written).as_deref(), taker.this(), &taker.remedy)),
            None if matches!(value, Ty::Absent) => return,
            None => format!(
                "{opening}, but {} is {} — a record type takes a record (a bound record, a node, or a write); declare a value type ('<text>', '<{{ … }}>') to take a value",
                taker.this(),
                spell_type(value)
            ),
        };
        self.report(taker.code(), said, span);
    }
}


/// A value handed to a declared value type: its type (a record as a value),
/// what it may hold where its type cannot say, and how it is written.
pub(crate) struct Handing<'a> {
    pub value: Option<Ty>,
    pub may_hold: Option<&'a Ty>,
    pub written: Option<Writing<'a>>,
    /// How a message names the value (`Taker::this`, or what an op hands).
    pub this: String,
    /// The function the value is the answer of, where the place knows it
    /// without the value being written as an expression (`s: <T> = f(x)`).
    pub call: Option<String>,
    pub span: Span,
}

impl Handing<'_> {
    /// The value quoted as written, where a message names what it may hold.
    fn named(&self) -> String {
        match self.written.map(|written| written.raw()) {
            Some(raw) if !raw.is_empty() => format!("'{raw}'"),
            _ => self.this.clone(),
        }
    }
}

impl Checker<'_> {
    /// A value handed to a declared value type: what it may hold, the
    /// declared option or date it meets (`meet_declared`), its brands, its
    /// absence, a record's keys, then its kind.
    pub(crate) fn fit_value(&mut self, handing: Handing<'_>, target: &Ty, taker: &Taker) {
        if self.fit_may_hold(&handing, target, taker) {
            return;
        }
        let Handing { value, written, ref this, ref call, span, .. } = handing;
        let call = call.clone();
        let opening = taker.opening(&spell_type(target));
        let got = match self.meet_declared(Meeting { written, found: value.as_ref(), span }, target, taker) {
            Some(Met::Typed { refused, typed }) => {
                refused.into_iter().for_each(|refused| self.push(refused));
                Some(typed)
            }
            Some(met) => {
                if let Met::Refused(refused) = met {
                    self.push(refused);
                }
                return;
            }
            None => value,
        };
        if unvouched_for_a_brand(got.as_ref(), target) {
            self.report(codes::BRAND_REQUIRED, brand_required_message(&opening, this, got.as_ref()), span);
            return;
        }
        let Some(got) = got else { return };
        let parsed = written.and_then(|written| written.expression());
        if let Some(literal) = crate::families::arg_fit::string_literal_of(parsed.as_ref())
            && self.report_enum_literal(literal, strip_absent(target), span)
        {
            return;
        }
        if let Some(absence) = absence_misfit(&got, target) {
            let call = call.or_else(|| written.and_then(|written| self.call_answered(written.raw())));
            self.report(taker.code(), format!("{opening}, but {}", absence.said_of_call(call.as_deref(), this, &taker.remedy)), span);
            return;
        }
        // `null` where the record type may be absent: the absence rule above passed it.
        if let (Ty::Dict { shape: Some(keys), .. }, false) = (strip_absent(target), matches!(got, Ty::Absent)) {
            let literal = matches!(parsed, Some(Expression::Object { .. }));
            self.fit_keys(keys, strip_absent(&got), literal, (&opening, this, taker.code()), Keyed::Record, span);
            return;
        }
        if let Some((keys, members)) = listed_records(strip_absent(target), strip_absent(&got)) {
            // A member is a record below the value handed over: its keys are
            // judged however the list reached here, as 0.18.0's equality did.
            for member in &members {
                self.fit_keys(keys, member, true, (&opening, this, taker.code()), Keyed::Member, span);
            }
            return;
        }
        if field_assignable(&got, target) {
            return;
        }
        let (source, wanted) = (strip_absent(&got), strip_absent(target));
        if lacks_a_brand(source, wanted) {
            self.report(codes::BRAND_REQUIRED, brand_required_message(&opening, this, Some(source)), span);
            return;
        }
        if let Some(member) = absent_member_misfit(source, wanted) {
            let member = spell_type(member);
            let message = format!("{opening}, but a member of {this} may be absent — declare <({member} | null)[]>, or keep the members that are present: 'filter(xs, (x) => x != null)'");
            self.report(taker.code(), message, span);
            return;
        }
        let said = taker.kind_misfit(target, this, source);
        if let Some(refused) = written.and_then(|written| written.slot()).and_then(|(slot, scope)| self.value_itself_refusal(slot, scope, (target, &|ty| field_assignable(ty, wanted)), (taker.code(), &said))) {
            self.push(refused);
            return;
        }
        let as_list = match (written, wanted) {
            (Some(written), Ty::List { of, .. }) if field_assignable(source, of) => Some((written.slot().map(|(slot, _)| slot.span), list_argument_rewrite(written.raw()))),
            _ => None,
        };
        let mut diagnostic = Diagnostic::error(taker.code(), said, span);
        if let Some((at, text)) = as_list {
            diagnostic.message = format!("{} — pass it as a list: '{text}'", diagnostic.message);
            // A value read out of a slot has no place of its own to edit.
            diagnostic.fix = at.map(|at| serde_json::json!({ "edits": [{ "span": at, "text": text }] }));
        }
        self.push(diagnostic);
    }

    /// A record or a file the value may hold, which a value type takes
    /// neither of, where the value's own type cannot say so (no union mixes
    /// a record with a value). True when refused.
    pub(crate) fn fit_may_hold(&mut self, handing: &Handing<'_>, target: &Ty, taker: &Taker) -> bool {
        let walk = HeldWalk::taken_by(Some(target));
        let Some(hidden) = handle_within(handing.may_hold, &walk) else { return false };
        if handle_within(handing.value.as_ref(), &walk).is_some() {
            return false;
        }
        let steps = spell_held_steps(&hidden.steps);
        let file = matches!(hidden.handle, Ty::File);
        let held = spell_type(&hidden.handle);
        let where_ = if steps.is_empty() { format!("may be {held}") } else { format!("may hold {held} at '{steps}'") };
        let repair = if file { "Pass its text ('READ(f)')".to_string() } else { crate::families::calls::narrow_to_record_remedy() };
        let wanted = spell_type(target);
        let message = format!(
            "{}, but {} {where_} — {}, not a value, and such a union is no {wanted}, as in TypeScript. {repair}, or fill every arm with a value",
            taker.opening(&wanted),
            handing.named(),
            if file { "a file" } else { "a record" }
        );
        self.report(taker.own_code(codes::CALL_ARG_MAYBE_RECORD), message, handing.span);
        true
    }

    /// A value against a declared record type's keys: every required key
    /// present and given a value that fits it, and no key the type lacks
    /// (TypeScript's excess property check) where `excess` says to judge
    /// that: a record written in place, or a member of the list handed over.
    /// A record below them is always judged for keys its type lacks
    /// (`excess_below`). `keyed` says whether the value is the record or a
    /// member of the list handed over.
    fn fit_keys(&mut self, keys: &JsMap<Option<Ty>>, got: &Ty, excess: bool, (opening, this, code): (&str, &str, &'static str), keyed: Keyed, span: Span) {
        let (this, its) = match keyed {
            Keyed::Record => (this.to_string(), "its"),
            Keyed::Member => (format!("a member of {this}"), "a member's"),
        };
        let Ty::Dict { shape: supplied, .. } = got else {
            self.report(code, format!("{opening}, but {this} is {}", spell_type(got)), span);
            return;
        };
        let required: Vec<&String> = keys.0.iter().filter(|(_, t)| t.as_ref().is_some_and(|t| !may_be_absent(t))).map(|(k, _)| k).collect();
        let quoted = |names: &[&String]| names.iter().map(|k| format!("'{k}'")).collect::<Vec<_>>().join(", ");
        let Some(supplied) = supplied else {
            if !required.is_empty() {
                self.report(code, format!("{opening}, but {this} is {}, whose keys are data — nothing says it has {}", spell_type(got), quoted(&required)), span);
            }
            return;
        };
        let missing: Vec<&String> = required.iter().copied().filter(|k| !supplied.0.contains_key(k.as_str())).collect();
        if !missing.is_empty() {
            let which = if missing.len() == 1 { "the key" } else { "the keys" };
            self.report(code, format!("{opening}, but {this} is missing {which} {}", quoted(&missing)), span);
        }
        if excess {
            let excess: Vec<&String> = supplied.0.keys().filter(|k| !keys.0.contains_key(k.as_str())).collect();
            if let Some(first) = excess.first() {
                let which = if excess.len() == 1 { "key" } else { "keys" };
                let known: Vec<&String> = keys.0.keys().collect();
                let lacking = match keyed {
                    Keyed::Record => format!("which has no {which}"),
                    Keyed::Member => format!("whose members have no {which}"),
                };
                self.report(code, format!("{opening}, {lacking} {}{}", quoted(&excess), crate::meta::did_you_mean(first, &known)), span);
            }
        }
        // A written member met its declared type where the value did (`meet_declared`).
        for (key, key_ty) in &keys.0 {
            let (Some(key_ty), Some(Some(given))) = (key_ty, supplied.0.get(key)) else { continue };
            if let Some(absence) = absence_misfit(given, key_ty) {
                let said = absence.said("the value given for it", &crate::binding_types::key_absence_remedy(key));
                self.report(code, format!("{opening}, and {its} key '{key}' is required, but {said}"), span);
            } else if lacks_a_brand(given, key_ty) || unvouched_for_a_brand(Some(given), key_ty) {
                self.report(codes::BRAND_REQUIRED, brand_required_message(&format!("{opening}, and {its} key '{key}' takes {}", spell_type(strip_absent(key_ty))), "the value given for it", Some(given)), span);
            } else if !field_assignable(given, key_ty) {
                self.report(code, format!("{opening}, and {its} key '{key}' takes {}, but the value given for it is {}", spell_type(strip_absent(key_ty)), spell_type(strip_absent(given))), span);
            } else {
                let mut found = Vec::new();
                excess_below(key_ty, given, &mut vec![HeldStep::Key(key.clone())], &mut found);
                for Excess { at, keys: lacked, near } in found {
                    let which = if lacked.len() == 1 { "key" } else { "keys" };
                    self.report(code, format!("{opening}, and the record at '{at}' in {this} has no {which} {}{near}", quoted(&lacked.iter().collect::<Vec<_>>())), span);
                }
            }
        }
    }
}

/// Keys a record below the value handed over holds that its declared record
/// type does not name, at any depth, through records and lists. Such a
/// record is refused for them whether it is written in place (TypeScript's
/// excess property check on a fresh literal) or reached through a name (as
/// 0.18.0 refused it, by equality). An open record names no keys and takes
/// any.
fn excess_below(declared: &Ty, given: &Ty, path: &mut Vec<HeldStep>, found: &mut Vec<Excess>) {
    match (strip_absent(declared), strip_absent(given)) {
        (Ty::Dict { shape: Some(keys), .. }, Ty::Dict { shape: Some(supplied), .. }) => {
            let lacked: Vec<String> = supplied.0.keys().filter(|k| !keys.0.contains_key(k.as_str())).cloned().collect();
            if let Some(first) = lacked.first() {
                let known: Vec<&String> = keys.0.keys().collect();
                found.push(Excess { at: spell_held_steps(path), near: crate::meta::did_you_mean(first, &known), keys: lacked });
            }
            for (key, asked) in &keys.0 {
                let (Some(asked), Some(Some(given))) = (asked, supplied.0.get(key)) else { continue };
                path.push(HeldStep::Key(key.clone()));
                excess_below(asked, given, path, found);
                path.pop();
            }
        }
        (Ty::List { of: asked, .. }, given) => {
            let members: Vec<Ty> = match given {
                Ty::List { of, .. } => union_members(of),
                Ty::Tuple { of, rest } => tuple_members(of, rest.as_ref()).into_iter().flatten().flat_map(|member| union_members(&member)).collect(),
                _ => return,
            };
            for member in &members {
                path.push(HeldStep::Member);
                excess_below(asked, member, path, found);
                path.pop();
            }
        }
        (_, Ty::Union(members)) => members.iter().for_each(|member| excess_below(declared, member, path, found)),
        _ => {}
    }
}

/// A record below the value handed over, where it is (`spell_held_steps`),
/// the keys it holds that its declared type lacks, and a near name.
struct Excess {
    at: String,
    keys: Vec<String>,
    near: String,
}

/// Whose keys `fit_keys` fits: the value handed over, or each member of
/// the list it is.
#[derive(Clone, Copy)]
enum Keyed {
    Record,
    Member,
}

/// A list of records of values, or of lists of them, handed to a declared
/// one: the declared record's keys, and each kind of record the list holds.
/// None where a member is no record of values, or may be absent where the
/// declared member may not be: the fit after `fit_keys` says those.
fn listed_records<'a>(target: &'a Ty, got: &Ty) -> Option<(&'a JsMap<Option<Ty>>, Vec<Ty>)> {
    let keys = innermost_keys(target)?;
    let records = records_within(target, got)?;
    (!records.is_empty()).then_some((keys, records))
}

/// The keys of the record a declared list holds, through lists of lists.
fn innermost_keys(target: &Ty) -> Option<&JsMap<Option<Ty>>> {
    let Ty::List { of, .. } = target else { return None };
    match strip_absent(of) {
        Ty::Dict { shape: Some(keys), .. } => Some(keys),
        inner @ Ty::List { .. } => innermost_keys(inner),
        _ => None,
    }
}

/// The records a list handed to `target` holds, through lists of lists:
/// None where a member is no record of values, or may be absent where the
/// declared member may not be.
fn records_within(target: &Ty, got: &Ty) -> Option<Vec<Ty>> {
    let Ty::List { of: wanted, .. } = target else { return None };
    let members = list_members(wanted, got)?;
    match strip_absent(wanted) {
        inner @ Ty::List { .. } => members.iter().map(|member| records_within(inner, strip_absent(member))).collect::<Option<Vec<_>>>().map(|lists| lists.concat()),
        _ => members.iter().all(|member| matches!(member, Ty::Dict { .. })).then_some(members),
    }
}

/// The present members of a list or tuple handed to a list of `wanted`
/// (a member that never arrives is none): None where it is no list, or a
/// member may be absent where `wanted` may not be.
fn list_members(wanted: &Ty, got: &Ty) -> Option<Vec<Ty>> {
    let members: Vec<Ty> = match got {
        Ty::List { of, .. } if !may_be_absent(of) || may_be_absent(wanted) => union_members(of),
        Ty::Tuple { of, rest } => {
            let members = tuple_members(of, rest.as_ref()).into_iter().collect::<Option<Vec<Ty>>>()?;
            if members.iter().any(may_be_absent) && !may_be_absent(wanted) {
                return None;
            }
            members.iter().flat_map(union_members).collect()
        }
        _ => return None,
    };
    Some(members.into_iter().filter(|member| !matches!(member, Ty::Absent | Ty::Never)).collect())
}

/// `listArgumentRewrite`: the value written as a list of one.
fn list_argument_rewrite(raw: &str) -> String {
    let raw = raw.trim();
    if raw.contains("->") { format!("[...{raw}]") } else { format!("[{raw}]") }
}
