//! `ai("…")` answers free text: the engine makes every reply text, or absent
//! where the model gives none. A value with a shape (an option, a number, a
//! date) is extraction's: a declared shape read with `extractOne`. Where an
//! `ai()` call itself is refused because another type is wanted, the
//! refusal says so, from here.

use movement_parser::lowering::expression::Expression;

use crate::types::field::{Ty, field_assignable, strip_absent, unbranded};

const SHAPED_ELSEWHERE: &str = "ai() answers free text: for a value with a shape, declare the shape and read it with `extractOne` (`extract` for a list)";

/// Whether `expr` is a model's answer written in place. Through a name bound
/// to one, the value is only text.
pub fn is_model_answer(expr: &Expression) -> bool {
    matches!(expr, Expression::Llm { .. })
}

/// `message`, a refusal of `refused` because another type is wanted, with
/// where a shaped value comes from added when `refused` is an `ai()` call.
pub fn said_of(message: String, refused: &Expression) -> String {
    if !is_model_answer(refused) {
        return message;
    }
    if message.ends_with('.') { format!("{message} {SHAPED_ELSEWHERE}.") } else { format!("{message}. {SHAPED_ELSEWHERE}.") }
}

/// Whether a field or parameter of type `target` does not take an `ai()`
/// call's answer: it takes no text. Text into an option or a date is
/// otherwise left to the system that holds it; a model's free text there is
/// refused, as a shape is what such a field wants.
pub fn refused_into(expr: &Expression, target: Option<&Ty>) -> bool {
    is_model_answer(expr) && target.is_some_and(|target| !field_assignable(&Ty::Text, strip_absent(&unbranded(target))))
}
