//! Plain text written where an option with fixed choices, or a date, is taken
//! (0.17). TypeScript refuses a `string` where `"Seed" | "Series A"` is asked
//! for, and keeps a written literal's own type where the place asks for one
//! (its contextual typing), so `flag ? "Seed" : "Series A"` fits. A place is
//! a write's field, a typed variable, a typed parameter's argument and a
//! `return` against a declared return type; each meets what is written here
//! (`meet_declared`, and the write's own fit, `field_kinds_compatible`). A
//! name holding text with no declared type is text: nothing is inferred
//! through it.

use movement_parser::ast::ExprSlot;
use movement_parser::lowering::expression::{Expression, ListElement, StaticValue};

use crate::codes;
use crate::diagnostic::Diagnostic;
use crate::scope::ScopeId;
use crate::types::field::{PlainTextMisfit, Ty, field_assignable, is_maybe_absent, plain_text_misfit, spell_type, strip_absent, unbranded, union_members, unwrap_list, value_union};

/// The type of a written text where `target` is taken: the option it is one
/// of, a date where a date is taken, or else text. Where `checked_as_written`,
/// a text that is no choice is left to the check of written options
/// (MOV_ENUM_UNKNOWN_VALUE, which reads every text `written_texts` reaches),
/// and typed as the option so the fault is said once.
fn written_text_type(text: &str, target: &Ty, checked_as_written: bool) -> Ty {
    let takers = union_members(&unbranded(&unwrap_list(target)));
    for taker in &takers {
        match taker {
            Ty::Enum { options, .. } if options.iter().any(|o| o == text) => return taker.clone(),
            Ty::Date => return Ty::Date,
            _ => {}
        }
    }
    if checked_as_written && let Some(option) = takers.iter().find(|t| matches!(t, Ty::Enum { .. })) {
        return option.clone();
    }
    Ty::Text
}

fn takes_an_option(target: &Ty) -> bool {
    union_members(&unbranded(&unwrap_list(target))).iter().any(|t| matches!(t, Ty::Enum { .. }))
}

/// `e`'s type where `target` is taken: written texts as `written_text_type`
/// types them, through a conditional's branches, a fallback's values and a
/// list literal's members, and anything else as it infers.
fn contextual_type(e: &Expression, target: &Ty, checked_as_written: bool, infer: &mut dyn FnMut(&Expression) -> Option<Ty>) -> Option<Ty> {
    match e {
        Expression::Static { value: StaticValue::String(text) } => Some(written_text_type(text, target, checked_as_written)),
        // A written number is judged by its text where an option is taken
        // (`Rating: 3` where the choices are "1", "2", "3").
        Expression::Static { value: StaticValue::Number(n) } if takes_an_option(target) => {
            Some(match written_text_type(&movement_parser::util::js::number_to_string(n.0), target, checked_as_written) {
                option @ Ty::Enum { .. } => option,
                _ => Ty::Number,
            })
        }
        Expression::Conditional { then, else_, .. } => {
            value_union(&[contextual_type(then, target, checked_as_written, infer)?, contextual_type(else_, target, checked_as_written, infer)?])
        }
        Expression::Function { fn_, args } if fn_ == "coalesce" => {
            let typed: Option<Vec<Ty>> = args.iter().map(|arg| contextual_type(arg, target, checked_as_written, infer)).collect();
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
        self.typed_against(slot, scope, target, true)
    }

    fn typed_against(&self, slot: &ExprSlot, scope: ScopeId, target: &Ty, checked_as_written: bool) -> Option<Ty> {
        let e = crate::slots::expression_of_slot(slot).ok()?;
        let env = self.typing_env(scope);
        contextual_type(&e, target, checked_as_written, &mut |part| crate::types::Typing::new(&env, slot.span).infer(part))
    }

    /// Where a declared type that takes only choices or dates (a typed
    /// variable, a typed parameter, a declared return) meets the value
    /// written in `slot`: whether the value fits it, typed against it, or its
    /// refusal. `None` where the type takes text, or the value is no plain
    /// text: the place's own fit judges it.
    pub(crate) fn meet_declared(&self, slot: &ExprSlot, scope: ScopeId, target: &Ty, taker: &Taker) -> Option<Met> {
        plain_text_misfit(&Ty::Text, target)?;
        let e = crate::slots::expression_of_slot(slot).ok()?;
        if let Some(refused) = unchosen_written_text(&e, target, slot) {
            return Some(Met::Refused(refused));
        }
        let typed = self.typed_against(slot, scope, target, true)?;
        if is_maybe_absent(Some(&typed)) && !is_maybe_absent(Some(target)) {
            return None;
        }
        if field_assignable(&typed, target) {
            return Some(Met::Fits);
        }
        let misfit = plain_text_misfit(&typed, target)?;
        Some(Met::Refused(plain_text_refusal(misfit, taker, target, slot)))
    }
}

/// The texts written in `e` that `contextual_type` reaches (through `? :`,
/// `??` and, where `into_list`, a list literal's members and spreads): those
/// the check of written options judges.
pub(crate) fn written_texts(e: &Expression, into_list: bool, into: &mut Vec<String>) {
    match e {
        Expression::Static { value: StaticValue::String(text) } => into.push(text.clone()),
        Expression::Conditional { then, else_, .. } => {
            written_texts(then, into_list, into);
            written_texts(else_, into_list, into);
        }
        Expression::Function { fn_, args } if fn_ == "coalesce" => args.iter().for_each(|arg| written_texts(arg, into_list, into)),
        Expression::List { elements } if into_list => {
            for element in elements {
                match element {
                    ListElement::Expression(member) => written_texts(member, false, into),
                    ListElement::Spread(spread) => written_texts(&spread.expression, true, into),
                }
            }
        }
        _ => {}
    }
}

/// The first text written in `e` that is no choice of the option `target`
/// takes, refused as the check of written options refuses it.
fn unchosen_written_text(e: &Expression, target: &Ty, slot: &ExprSlot) -> Option<Diagnostic> {
    let into_list = matches!(strip_absent(target), Ty::List { .. });
    let option = union_members(&unbranded(&unwrap_list(target))).into_iter().find(|t| matches!(t, Ty::Enum { .. }))?;
    let mut texts = Vec::new();
    written_texts(e, into_list, &mut texts);
    texts.iter().find_map(|text| crate::families::values::check_enum_literal(text, &option)).map(|refused| {
        let mut diagnostic = Diagnostic::error(refused.code, refused.message, slot.span);
        diagnostic.severity = refused.severity;
        diagnostic
    })
}

/// What `meet_declared` found.
pub(crate) enum Met {
    Fits,
    Refused(Diagnostic),
}

/// What takes a value, as a refusal names it: `takes` opens the message
/// before the type (`'Stage' on Company is`, `'s' is declared`), `after`
/// follows it (an argument's place), and `written` is the type as a variable
/// would be declared with it, between the brackets: the field's own type
/// borrowed by path, or the type the place declares.
pub(crate) struct Taker {
    pub takes: String,
    pub after: String,
    pub written: Option<String>,
}

/// The most choices a refusal lists.
const LISTED_CHOICES: usize = 5;

/// The refusal of plain text written where `taker` takes `target`. A value
/// that is a name is the variable to type.
pub(crate) fn plain_text_refusal(misfit: PlainTextMisfit, taker: &Taker, target: &Ty, slot: &ExprSlot) -> Diagnostic {
    let raw = slot.raw.trim();
    let Taker { takes, after, written } = taker;
    match misfit {
        PlainTextMisfit::Option => {
            let options: Vec<String> = union_members(&unbranded(&unwrap_list(target)))
                .into_iter()
                .find_map(|t| match t {
                    Ty::Enum { options, .. } => Some(options),
                    _ => None,
                })
                .unwrap_or_default();
            let mut choices: Vec<String> = options.iter().take(LISTED_CHOICES).map(|o| format!("\"{o}\"")).collect();
            if options.len() > LISTED_CHOICES {
                choices.push("…".to_string());
            }
            let named = crate::slots::is_bare_ident(raw).then_some(raw);
            let this = named.map_or_else(|| "this".to_string(), |name| format!("'{name}'"));
            let (declare, type_) = match written {
                Some(written) => (String::new(), written.clone()),
                None => {
                    let list = if matches!(strip_absent(target), Ty::List { .. }) { "[]" } else { "" };
                    (format!("declare `type Choice = <{}>`, then ", spell_type(strip_absent(&unwrap_list(target)))), format!("Choice{list}"))
                }
            };
            // Only a name is set somewhere it could be typed.
            let typed = named.map_or_else(String::new, |name| format!(", or type '{name}' where it is set: {declare}`{name}: <{type_}> = …`"));
            Diagnostic::error(
                codes::ENUM_PLAIN_TEXT,
                format!(
                    "{takes} {}{after}, and {this} is text, which may be any text. Write the choice inline (one of {}, or a conditional between them){typed}",
                    spell_type(target),
                    choices.join(", ")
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
                    "{takes} {place}{after}, and this is text. Read text that holds a date with `Date.parse({read})`, which answers absent where it holds none: fill it (`Date.parse({read}) ?? …`) or write the field with '?:'. A date and time becomes a date with `DateTime.toDate(…)`"
                ),
                slot.span,
            )
        }
    }
}

/// The refusal of an option holding choices the field's options lack.
/// `said` opens the message with the field and its type.
pub(crate) fn lacked_choices_refusal(said: &str, lacked: &[String], target: &Ty, slot: &ExprSlot) -> Diagnostic {
    let raw = slot.raw.trim();
    let lacked: Vec<String> = lacked.iter().map(|choice| format!("\"{choice}\"")).collect();
    let first = union_members(&unbranded(&unwrap_list(target))).into_iter().find_map(|t| match t {
        Ty::Enum { options, .. } => options.into_iter().next(),
        _ => None,
    });
    let compared = match first {
        Some(first) if !raw.is_empty() && !raw.contains('\n') && raw.chars().count() <= 60 => format!(" (`{raw} == \"{first}\" ? \"{first}\" : …`)"),
        _ => String::new(),
    };
    let which = if lacked.len() == 1 { "which is no choice of it" } else { "which are no choices of it" };
    Diagnostic::error(
        codes::ENUM_UNKNOWN_VALUE,
        format!("{said}, and this may be {}, {which}. Write the choice inline, or compare the value and write a choice{compared}", lacked.join(" or ")),
        slot.span,
    )
}
