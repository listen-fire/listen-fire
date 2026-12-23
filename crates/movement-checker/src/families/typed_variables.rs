//! A variable's declared type (0.17), `s: <Thesis> = …`, written as a
//! parameter's is, or a field's type borrowed by path: TypeScript's
//! `const s: Thesis = …`. The value is held to the type by the one fit a
//! return and an argument meet too (`families::fit`, MOV_BINDING_TYPE), and
//! the name has the declared type, not the value's.

use movement_parser::ast::{AssignStatement, ParamTypeRef, RValue};

use crate::checker::Checker;
use crate::families::fit::Handing;
use crate::families::plain_text::{Place, Taker};
use crate::scope::ScopeId;
use crate::types::scope_env::SymbolTypes;

impl Checker<'_> {
    /// `s: <T> = …`: the type's own refusals, the value against it, and the
    /// types the name has. `bound` is what the value was typed as.
    pub(crate) fn check_typed_variable(&mut self, assign: &AssignStatement, written: &ParamTypeRef, bound: Option<&SymbolTypes>, scope: ScopeId) -> Option<SymbolTypes> {
        self.report_absent_over_aliases(written, scope);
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
        let taker = Taker {
            takes: format!("'{}' is declared", assign.name),
            after: String::new(),
            written: Some(crate::families::listens::spell_param_type(written)),
            place: Place::Variable,
            remedy: crate::binding_types::absence_remedy(Some(written)),
        };
        let (written, span) = match &assign.value {
            RValue::Expr { expr } => (Some((expr, scope)), expr.span),
            _ => (None, assign.span),
        };
        let may_hold = bound.and_then(|b| b.may_hold.as_ref());
        if let Some(target) = &declared.field {
            let value = bound.and_then(|b| crate::binding_types::value_of_plane(b.pos.as_ref(), b.field.as_ref()));
            let call = match &assign.value {
                RValue::Call { call } => Some(call.callee.clone()),
                _ => None,
            };
            self.fit_value(Handing { value, may_hold, written: written.map(Into::into), this: taker.this().to_string(), call, span }, target, &taker);
            return Some(SymbolTypes { field: Some(target.clone()), ..Default::default() });
        }
        let target = declared.pos.as_deref()?;
        let held = bound.and_then(|b| crate::binding_types::held_record_of(b.pos.as_ref(), b.field.as_ref()));
        let raw = written.map_or("", |(slot, _)| slot.raw.trim());
        self.fit_record_value((held.as_ref(), bound.and_then(|b| b.field.as_ref()), may_hold), target, &taker, (raw, span));
        Some(SymbolTypes { pos: Some(target.clone()), ..Default::default() })
    }
}
