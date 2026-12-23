//! One fit (0.17): a value handed to a declared type at a typed variable, a
//! declared return or an argument is judged here, by one rule per misfit and
//! one wording for each. A place keeps only what is its own: its code and the
//! opening of its message (`Taker`).

use movement_parser::ast::Span;
use movement_parser::catalog::types::JsMap;
use movement_parser::lowering::expression::{Expression, ListElement, ObjectMember};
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
        let said = (opening.as_str(), this.as_str(), taker.code());
        if let (Ty::Dict { shape: Some(keys), .. }, false) = (strip_absent(target), matches!(got, Ty::Absent)) {
            self.fit_keys(keys, strip_absent(&got), said, Keyed::Record, span);
            if !self.report_written_excess(target, parsed.as_ref(), &got, said, span) {
                self.fit_some_key(keys, strip_absent(&got), said, Keyed::Record, span);
            }
            return;
        }
        if let Some((keys, members)) = listed_records(strip_absent(target), strip_absent(&got)) {
            for member in &members {
                self.fit_keys(keys, member, said, Keyed::Member, span);
            }
            if !self.report_written_excess(target, parsed.as_ref(), &got, said, span) {
                for member in &members {
                    self.fit_some_key(keys, member, said, Keyed::Member, span);
                }
            }
            return;
        }
        if field_assignable(&got, target) {
            self.report_written_excess(target, parsed.as_ref(), &got, said, span);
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

    /// A value against a declared record type's keys, by type alone: every
    /// required key present and given a value that fits it. A key the type
    /// does not name is the written value's to refuse (`written_excess`).
    /// `keyed` says whether the value is the record or a member of the list
    /// handed over.
    fn fit_keys(&mut self, keys: &JsMap<Option<Ty>>, got: &Ty, (opening, this, code): (&str, &str, &'static str), keyed: Keyed, span: Span) {
        self.fit_keys_of(keys, got, (opening, this, code), keyed, false, span);
    }

    /// `union_member`: the value is one member of a union of records, which `this` names.
    fn fit_keys_of(&mut self, keys: &JsMap<Option<Ty>>, got: &Ty, (opening, this, code): (&str, &str, &'static str), keyed: Keyed, union_member: bool, span: Span) {
        if let Some(members) = records_of_union(got) {
            for member in members {
                self.fit_keys_of(keys, member, (opening, &format!("the member {} of {this}", spell_type(member)), code), keyed, true, span);
            }
            return;
        }
        let (this, whose) = match keyed {
            Keyed::Record => (this.to_string(), "its key"),
            Keyed::Member => (format!("a member of {this}"), "a member's key"),
        };
        let whose = |key: &String| if union_member { format!("the key '{key}' of {this}") } else { format!("{whose} '{key}'") };
        let Ty::Dict { shape: supplied, .. } = got else {
            self.report(code, format!("{opening}, but {this} is {}", spell_type(got)), span);
            return;
        };
        let required: Vec<&String> = keys.0.iter().filter(|(_, t)| t.as_ref().is_some_and(|t| !may_be_absent(t))).map(|(k, _)| k).collect();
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
        // A written member met its declared type where the value did (`meet_declared`).
        for (key, key_ty) in &keys.0 {
            let (Some(key_ty), Some(Some(given))) = (key_ty, supplied.0.get(key)) else { continue };
            if let Some(absence) = absence_misfit(given, key_ty) {
                let said = absence.said("the value given for it", &crate::binding_types::key_absence_remedy(key));
                self.report(code, format!("{opening}, and {} is required, but {said}", whose(key)), span);
            } else if lacks_a_brand(given, key_ty) || unvouched_for_a_brand(Some(given), key_ty) {
                self.report(codes::BRAND_REQUIRED, brand_required_message(&format!("{opening}, and {} takes {}", whose(key), spell_type(strip_absent(key_ty))), "the value given for it", Some(given)), span);
            } else if !field_assignable(given, key_ty) {
                self.report(code, format!("{opening}, and {} takes {}, but the value given for it is {}", whose(key), spell_type(strip_absent(key_ty)), spell_type(strip_absent(given))), span);
            }
        }
    }

    /// A record with keys, none of which a declared record type of only
    /// optional keys names (`shares_no_optional_key`), as TypeScript's weak
    /// type check refuses it. A record written in place is told this by the
    /// keys its type lacks instead (`report_written_excess`).
    fn fit_some_key(&mut self, keys: &JsMap<Option<Ty>>, got: &Ty, (opening, this, code): (&str, &str, &'static str), keyed: Keyed, span: Span) {
        if let Some(members) = records_of_union(got) {
            for member in members {
                self.fit_some_key(keys, member, (opening, &format!("the member {} of {this}", spell_type(member)), code), keyed, span);
            }
            return;
        }
        let Ty::Dict { shape: Some(supplied), .. } = got else { return };
        if !crate::types::field::shares_no_optional_key(supplied, keys) {
            return;
        }
        let this = match keyed {
            Keyed::Record => this.to_string(),
            Keyed::Member => format!("a member of {this}"),
        };
        let (named, has): (Vec<&String>, Vec<&String>) = (keys.0.keys().collect(), supplied.0.keys().collect());
        let key = |names: &[&String]| format!("{} {}", if names.len() == 1 { "key" } else { "keys" }, quoted(names));
        // Not "optional": a key declared `T | null` may be left out as one written `a?: T` may.
        let left_out = if named.len() == 1 { "which may be left out" } else { "each of which may be left out" };
        self.report(code, format!("{opening}, but {this} has none of its keys: it names only the {}, {left_out}, and {this} has the {}", key(&named), key(&has)), span);
    }

    /// The one refusal of a key a declared record type does not name: on a
    /// record written in place, at any depth of what is written
    /// (`written_excess`), as TypeScript's excess property check refuses a
    /// fresh literal. The record handed over is told "which has no key", a
    /// member of a list handed over "whose members have no key", and a
    /// record below them by its path. True when the record handed over, or
    /// a member of the list handed over, was told.
    fn report_written_excess(&mut self, declared: &Ty, written: Option<&Expression>, got: &Ty, (opening, this, code): (&str, &str, &'static str), span: Span) -> bool {
        let Some(written) = written else { return false };
        let mut found = Vec::new();
        written_excess(declared, written, Some(got), &mut Vec::new(), &mut found);
        let told_of_itself = found.iter().any(|excess| excess.at.iter().all(|step| matches!(step, HeldStep::Member)));
        for Excess { at, keys: lacked, near } in found {
            let which = if lacked.len() == 1 { "key" } else { "keys" };
            let lacked = quoted(&lacked.iter().collect::<Vec<_>>());
            let members = at.iter().take_while(|step| matches!(step, HeldStep::Member)).count();
            let said = match (members, at.len()) {
                (0, 0) => format!("{opening}, which has no {which} {lacked}{near}"),
                (members, all) if members == all => format!("{opening}, whose members have no {which} {lacked}{near}"),
                (0, _) => format!("{opening}, and the record at '{}' in {this} has no {which} {lacked}{near}", spell_held_steps(&at)),
                (members, _) => format!("{opening}, and the record at '{}' in a member of {this} has no {which} {lacked}{near}", spell_held_steps(&at[members..])),
            };
            self.report(code, said, span);
        }
        told_of_itself
    }
}

fn quoted(names: &[&String]) -> String {
    names.iter().map(|k| format!("'{k}'")).collect::<Vec<_>>().join(", ")
}

/// Keys a record written in place holds that its declared record type does
/// not name, walking what is written alongside the declared type: into the
/// members of a record or a list written in place, never into a value that
/// reaches here otherwise (a name, a call, a field read, a conditional),
/// which is judged by its type alone (`field_assignable`, which takes keys
/// it does not ask for). `got` is the type of what is written, where known:
/// a member whose type does not fit is refused by type, and not walked.
/// Against a union, a key is extra when no member names it; against a map,
/// each value is walked against what the map holds.
fn written_excess(declared: &Ty, written: &Expression, got: Option<&Ty>, path: &mut Vec<HeldStep>, found: &mut Vec<Excess>) {
    let declared = strip_absent(declared);
    match written {
        Expression::Object { entries } => {
            let records: Vec<&Ty> = declared_members(declared).filter(|member| matches!(member, Ty::Dict { .. })).collect();
            if records.is_empty() {
                return;
            }
            let named = |record: &&Ty| matches!(record, Ty::Dict { shape: Some(_), .. });
            let entries: Vec<(&String, &Expression)> = entries
                .iter()
                .filter_map(|entry| match entry {
                    ObjectMember::Entry { key, value } => Some((key, value)),
                    ObjectMember::Spread(_) => None,
                })
                .collect();
            if records.iter().all(named) {
                let known: Vec<&String> = records.iter().filter_map(|record| record_keys(record)).flat_map(|keys| keys.0.keys()).collect();
                let lacked: Vec<String> = entries.iter().map(|(key, _)| *key).filter(|key| !known.contains(key)).cloned().collect();
                if let Some(first) = lacked.first() {
                    found.push(Excess { at: path.clone(), near: crate::meta::did_you_mean(first, &known), keys: lacked });
                }
            }
            let supplied = match got.map(strip_absent) {
                Some(Ty::Dict { shape: Some(supplied), .. }) => Some(supplied),
                _ => None,
            };
            for (key, value) in entries {
                let asked: Vec<Ty> = records
                    .iter()
                    .filter_map(|record| match record {
                        Ty::Dict { shape: Some(keys), .. } => keys.0.get(key).cloned().flatten(),
                        Ty::Dict { of, .. } => Some((**of).clone()),
                        _ => None,
                    })
                    .collect();
                let Some(asked) = one_or_union(asked) else { continue };
                let given = supplied.and_then(|supplied| supplied.0.get(key).cloned().flatten());
                if given.as_ref().is_some_and(|given| !fits_quietly(given, &asked)) {
                    continue;
                }
                path.push(HeldStep::Key(key.clone()));
                written_excess(&asked, value, given.as_ref(), path, found);
                path.pop();
            }
        }
        Expression::List { elements } => {
            let lists: Vec<Ty> = declared_members(declared)
                .filter_map(|member| match member {
                    Ty::List { of, .. } => Some((**of).clone()),
                    _ => None,
                })
                .collect();
            let Some(asked) = one_or_union(lists) else { return };
            let spread = elements.iter().any(|element| matches!(element, ListElement::Spread(_)));
            let given = |index: usize| match got.map(strip_absent) {
                Some(Ty::Tuple { of, .. }) if !spread && of.len() == elements.len() => of[index].clone(),
                Some(Ty::List { of, .. }) => Some((**of).clone()),
                _ => None,
            };
            for (index, element) in elements.iter().enumerate() {
                let ListElement::Expression(element) = element else { continue };
                path.push(HeldStep::Member);
                written_excess(&asked, element, given(index).as_ref(), path, found);
                path.pop();
            }
        }
        _ => {
            // A record or list written in a branch is walked as one written
            // in place; a branch that is a name or a call ends the walk there.
            for branch in branches(written) {
                written_excess(declared, branch, None, path, found);
            }
        }
    }
}

/// The values `value` may hand back as they are: a conditional's two
/// branches, and each side of `??` (lowered as `coalesce`); nothing
/// for any other value.
fn branches(value: &Expression) -> Vec<&Expression> {
    match value {
        Expression::Conditional { then, else_, .. } => vec![then, else_],
        Expression::Function { fn_, args } if fn_ == "coalesce" => args.iter().collect(),
        _ => Vec::new(),
    }
}

/// The types a declared type offers: a union's members, or the one type.
fn declared_members(declared: &Ty) -> impl Iterator<Item = &Ty> {
    let members: Vec<&Ty> = match declared {
        Ty::Union(members) => members.iter().map(strip_absent).collect(),
        one => vec![one],
    };
    members.into_iter()
}

fn record_keys(record: &Ty) -> Option<&JsMap<Option<Ty>>> {
    match record {
        Ty::Dict { shape: Some(keys), .. } => Some(keys),
        _ => None,
    }
}

/// The one type, or what the types offer side by side (a walk input, as
/// `arms_union` is, never a type a reader sees).
fn one_or_union(mut types: Vec<Ty>) -> Option<Ty> {
    match types.len() {
        0 => None,
        1 => types.pop(),
        _ => Some(Ty::Union(std::rc::Rc::new(types))),
    }
}

/// Whether a member's value fits its declared type with nothing for
/// `fit_keys` to refuse: its absence, its brands and its kind.
fn fits_quietly(given: &Ty, asked: &Ty) -> bool {
    absence_misfit(given, asked).is_none() && !lacks_a_brand(given, asked) && !unvouched_for_a_brand(Some(given), asked) && field_assignable(given, asked)
}

/// A record written in place, where it is (the steps from the value handed
/// over), the keys it holds that its declared type lacks, and a near name.
struct Excess {
    at: Vec<HeldStep>,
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

/// The members of a union whose every member is a record: each is judged by
/// the rules a single record gets, and the union fits when each member does,
/// as TypeScript fits a union of object types. None for any other value,
/// a union with a member that is no record included.
fn records_of_union(got: &Ty) -> Option<&[Ty]> {
    let Ty::Union(members) = got else { return None };
    members.iter().all(|member| matches!(member, Ty::Dict { .. })).then_some(members.as_slice())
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
