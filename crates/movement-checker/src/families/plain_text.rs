//! Plain text written where an option with fixed choices, or a date, is taken
//! (0.17). TypeScript refuses a `string` where `"Seed" | "Series A"` is asked
//! for, and keeps a written literal's own type where the place asks for one
//! (its contextual typing), so `flag ? "Seed" : "Series A"` fits. The fit
//! itself is `field_kinds_compatible`; this family types what is written
//! against the place, and says the refusal.

use movement_parser::ast::ExprSlot;
use movement_parser::lowering::expression::{Expression, ListElement, StaticValue};

use crate::codes;
use crate::diagnostic::Diagnostic;
use crate::scope::ScopeId;
use crate::types::field::{PlainTextMisfit, Ty, spell_type, strip_absent, unbranded, union_members, unwrap_list, value_union};

/// The type of a written text where `target` is taken: the option it is one
/// of, a date where a date is taken, or else text. Where `checked_as_written`,
/// a text that is no choice is left to the check of written options
/// (MOV_ENUM_UNKNOWN_VALUE, which reads a value that is one literal or a list
/// literal's members), and typed as its own option so the fault is said once.
fn written_text_type(text: &str, target: &Ty, checked_as_written: bool) -> Ty {
    let takers = union_members(&unbranded(&unwrap_list(target)));
    for taker in &takers {
        match taker {
            Ty::Enum { options, .. } if options.iter().any(|o| o == text) => return taker.clone(),
            Ty::Date => return Ty::Date,
            _ => {}
        }
    }
    if checked_as_written && takers.iter().any(|t| matches!(t, Ty::Enum { .. })) {
        return Ty::Enum { options: vec![text.to_string()], open: None };
    }
    Ty::Text
}

/// `e`'s type where `target` is taken: written texts as `written_text_type`
/// types them, through a conditional's branches, a fallback's values and a
/// list literal's members, and anything else as it infers.
fn contextual_type(e: &Expression, target: &Ty, checked_as_written: bool, infer: &mut dyn FnMut(&Expression) -> Option<Ty>) -> Option<Ty> {
    match e {
        Expression::Static { value: StaticValue::String(text) } => Some(written_text_type(text, target, checked_as_written)),
        Expression::Conditional { then, else_, .. } => {
            value_union(&[contextual_type(then, target, false, infer)?, contextual_type(else_, target, false, infer)?])
        }
        Expression::Function { fn_, args } if fn_ == "coalesce" => {
            let typed: Option<Vec<Ty>> = args.iter().map(|arg| contextual_type(arg, target, false, infer)).collect();
            value_union(&typed?)
        }
        Expression::List { elements } if matches!(strip_absent(target), Ty::List { .. }) => {
            let Ty::List { of, .. } = strip_absent(target) else { return None };
            let members: Option<Vec<Ty>> = elements
                .iter()
                .map(|element| match element {
                    ListElement::Expression(member) => contextual_type(member, of, checked_as_written, infer),
                    ListElement::Spread(spread) => infer(&spread.expression).map(|list| unwrap_list(&list)),
                })
                .collect();
            Some(match value_union(&members?) {
                Some(of) => Ty::list(of),
                None => return infer(e),
            })
        }
        _ => infer(e),
    }
}

impl crate::checker::Checker<'_> {
    /// The value written in `slot` typed where `target` is taken.
    pub(crate) fn written_against(&self, slot: &ExprSlot, scope: ScopeId, target: &Ty) -> Option<Ty> {
        let e = crate::slots::expression_of_slot(slot).ok()?;
        let env = self.typing_env(scope);
        contextual_type(&e, target, true, &mut |part| crate::types::Typing::new(&env, slot.span).infer(part))
    }
}

/// The refusal of plain text written into `field_name` of `target`. Its
/// example tests or reads the value as written where that reads well: a
/// name or a read for the test, any one short line for the conversion.
pub(crate) fn plain_text_refusal(misfit: PlainTextMisfit, (field_name, subject): (&str, &str), target: &Ty, slot: &ExprSlot) -> Diagnostic {
    let raw = slot.raw.trim();
    match misfit {
        PlainTextMisfit::Option => {
            let tested = if !raw.is_empty() && raw.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '`')) { raw } else { "t" };
            let choices: Vec<String> = union_members(&unbranded(&unwrap_list(target)))
                .into_iter()
                .find_map(|t| match t {
                    Ty::Enum { options, .. } => Some(options.into_iter().take(2).collect()),
                    _ => None,
                })
                .unwrap_or_default();
            let written_out = match choices.as_slice() {
                [one] => format!("\"{one}\""),
                [first, second, ..] => format!("{tested} == \"{first}\" ? \"{first}\" : \"{second}\""),
                [] => String::new(),
            };
            let option = spell_type(strip_absent(&unwrap_list(target)));
            Diagnostic::error(
                codes::ENUM_PLAIN_TEXT,
                format!(
                    "'{field_name}' on {subject} is {}, and this is text, which may be any text. Write the choices out, as `{written_out}`, or extract the value into the option type: declare `type Choice = <{option}>` and annotate a node's field `<Choice>`",
                    spell_type(target)
                ),
                slot.span,
            )
        }
        PlainTextMisfit::Date => {
            let read = if !raw.is_empty() && !raw.contains('\n') && raw.chars().count() <= 60 { raw } else { "t" };
            let place = if matches!(strip_absent(target), Ty::List { .. }) { "a list of dates" } else { "a date" };
            Diagnostic::error(
                codes::DATE_PLAIN_TEXT,
                format!(
                    "'{field_name}' on {subject} is {place}, and this is text. Read the text as a date with `Date.parse({read})`, which answers absent where the text holds no date: fill it (`Date.parse({read}) ?? …`) or write the field with '?:'"
                ),
                slot.span,
            )
        }
    }
}
