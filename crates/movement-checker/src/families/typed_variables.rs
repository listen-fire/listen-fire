//! A variable's declared type (0.17), `s: <Thesis> = …`, written as a
//! parameter's is, or a field's type borrowed by path: TypeScript's
//! `const s: Thesis = …`. The value is held to the type by the fit an
//! argument meets for a typed parameter (MOV_BINDING_TYPE), and the name has
//! the declared type, not the value's.

use movement_parser::ast::{AssignStatement, ParamTypeRef, RValue};

use crate::checker::Checker;
use crate::codes;
use crate::families::plain_text::{Meeting, Met, Place, Taker};
use crate::scope::ScopeId;
use crate::types::field::{Ty, brand_required_message, field_assignable, is_maybe_absent, lacks_a_brand, spell_type, strip_absent, unvouched_for_a_brand};
use crate::types::position::{describe_position, positions_match};
use crate::types::scope_env::SymbolTypes;

impl Checker<'_> {
    /// `s: <T> = …`: the type's own refusals, the value against it, and the
    /// types the name has. `bound` is what the value was typed as.
    pub(crate) fn check_typed_variable(&mut self, assign: &AssignStatement, written: &ParamTypeRef, bound: Option<&SymbolTypes>, scope: ScopeId) -> Option<SymbolTypes> {
        match written {
            ParamTypeRef::Name(reference) if reference.field.is_some() => {
                let borrowed = crate::binding_types::borrowed_spelling(reference)?;
                self.resolve_named_type(&borrowed, reference.span, scope)?;
            }
            ParamTypeRef::Value(value) => self.report_value_type(value, scope),
            _ => {
                self.check_param_type(written, scope);
                self.report_param_position(written, scope);
            }
        }
        let declared = self.plane_type_of(written, scope);
        let remedy = crate::binding_types::absence_remedy(Some(written));
        let name = &assign.name;
        let expected = format!("'{name}' is declared");
        let span = match &assign.value {
            RValue::Expr { expr } => expr.span,
            _ => assign.span,
        };
        if let Some(target) = &declared.field {
            let got = bound.and_then(|b| b.field.clone().or_else(|| b.pos.clone().map(|p| Ty::record(Some(p)))));
            let taker = Taker { takes: expected.clone(), after: String::new(), written: Some(crate::families::listens::spell_param_type(written)), place: Place::Variable, remedy: remedy.clone() };
            let written = match &assign.value {
                RValue::Expr { expr } => Some((expr, scope)),
                _ => None,
            };
            let got = match self.meet_declared(Meeting { written, found: got.as_ref(), span }, target, &taker) {
                Some(Met::Typed { refused, typed }) => {
                    refused.into_iter().for_each(|refused| self.push(refused));
                    Some(typed)
                }
                Some(met) => {
                    if let Met::Refused(refused) = met {
                        self.push(refused);
                    }
                    return Some(SymbolTypes { field: Some(target.clone()), ..Default::default() });
                }
                None => got,
            };
            if unvouched_for_a_brand(got.as_ref(), target) {
                self.report(codes::BRAND_REQUIRED, brand_required_message(&format!("{expected} {}", spell_type(target)), "this", got.as_ref()), span);
            } else if let Some(got) = got {
                let misfit = if is_maybe_absent(Some(&got)) && !is_maybe_absent(Some(target)) {
                    Some(format!("this may be absent — {remedy}"))
                } else {
                    match strip_absent(target) {
                        Ty::Dict { shape: Some(keys), .. } => crate::families::returns::record_return_misfit(keys, strip_absent(&got)),
                        _ if field_assignable(&got, target) => None,
                        _ if lacks_a_brand(&got, target) => {
                            self.report(codes::BRAND_REQUIRED, brand_required_message(&format!("{expected} {}", spell_type(target)), "this", Some(&got)), span);
                            None
                        }
                        _ => Some(format!("this is {}", spell_type(strip_absent(&got)))),
                    }
                };
                if let Some(misfit) = misfit {
                    self.report(codes::BINDING_TYPE, format!("{expected} {}, but {misfit}", spell_type(target)), span);
                }
            }
            return Some(SymbolTypes { field: Some(target.clone()), ..Default::default() });
        }
        let target = declared.pos.as_deref()?;
        if let RValue::Expr { expr } = &assign.value
            && crate::binding_types::is_written_null(expr)
            && crate::binding_types::refuses_absent_record(target)
        {
            self.report(codes::BINDING_TYPE, format!("{expected} {}, but null is absent, and this type may not be — {remedy}", describe_position(target)), span);
            return Some(SymbolTypes { pos: Some(target.clone()), ..Default::default() });
        }
        match bound.and_then(|b| b.pos.as_ref().or_else(|| crate::families::returns::joined_record(b.field.as_ref(), target))) {
            Some(source) if crate::types::position::absent_only_misfit(source, target) => {
                self.report(codes::BINDING_TYPE, format!("{expected} {}, but this may be absent — {remedy}", describe_position(target)), span);
            }
            Some(source) if positions_match(source, target) == Some(false) => {
                self.report(codes::BINDING_TYPE, format!("{expected} {}, but this is {}", describe_position(target), describe_position(source)), span);
            }
            Some(_) => {}
            None => {
                if let Some(field) = bound.and_then(|b| b.field.as_ref()) {
                    let empty = matches!(strip_absent(field), Ty::Record(Some(p)) if matches!(**p, crate::types::position::Position::MaybeEmpty(_)));
                    let misfit = if is_maybe_absent(Some(field)) || empty { format!("this may be absent — {remedy}") } else { format!("this is {}", spell_type(field)) };
                    self.report(codes::BINDING_TYPE, format!("{expected} {}, a record, but {misfit}", describe_position(target)), span);
                }
            }
        }
        Some(SymbolTypes { pos: Some(target.clone()), ..Default::default() })
    }
}
