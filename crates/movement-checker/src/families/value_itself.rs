//! A value written as text where the value itself is wanted. From 0.17
//! `DateTime.toIso(x)` answers text (before, a date), so where a date or a
//! date and time is wanted (a comparison with one, a function's parameter, a
//! module's field) and `x` is one, the mismatch raised there says that the
//! value itself is the remedy, and its fix removes the call, as `Text.from`'s
//! rewrite to the value itself does (`typed_spelling::unwrapped`). The rule
//! knows the call by its library row (`Builtin::text_of`), never by its name.
//!
//! The fix is asked: the call wrote the value in UTC, and as absent where it
//! read none, where the value itself is kept as it is held; a comparison, a
//! function given it, a sort by it and a module's field all see the
//! difference (movement-engine's embed::to_iso_value).

use movement_parser::ast::ExprSlot;
use movement_parser::lowering::expression::Expression;
use movement_parser::tree::MExpr;
use movement_parser::util::utf16::Utf16;

use crate::diagnostic::Diagnostic;
use crate::types::field::{Ty, is_maybe_absent, spell_type, strip_absent};
use crate::types::stdlib::Builtin;

/// The value a call answers written as text, where it is one the call was
/// given as itself: a date or a date and time.
pub struct TextOf<'e> {
    pub function: &'static Builtin,
    pub value: &'e Expression,
    pub ty: Ty,
}

/// `e`, where it calls a row that answers its argument written as text and
/// that argument (typed by `type_of`) is a date or a date and time.
pub fn text_of<'e>(e: &'e Expression, type_of: &mut dyn FnMut(&Expression) -> Option<Ty>) -> Option<TextOf<'e>> {
    let Expression::Function { fn_, args } = e else { return None };
    let function = crate::types::stdlib::stdlib_function_by_id(fn_)?;
    let value = args.get(function.text_of?)?;
    let ty = type_of(value)?;
    matches!(strip_absent(&ty), Ty::Date | Ty::Datetime).then_some(TextOf { function, value, ty })
}

impl TextOf<'_> {
    /// What the mismatch says: the call answers text and the value itself is
    /// what is wanted. Where the place refuses a value that may be absent
    /// (`absent_refused`) and this one may be, the value is to be filled
    /// first and no fix is offered, as removing the call would leave that
    /// refusal. The sentence naming `listen-fire upgrade --all` is added by
    /// `place_fixes` where, and only where, a fix is attached.
    pub fn said(&self, absent_refused: bool) -> String {
        let callee = movement_parser::surface::table::spell(self.function.name);
        let what = crate::families::values::with_article(&spell_type(strip_absent(&self.ty)));
        let source = crate::families::values::operand_source(self.value);
        let remedy = if absent_refused && is_maybe_absent(Some(&self.ty)) {
            format!(", and it may be absent: fill it first (`{} ?? …`)", source.as_deref().unwrap_or("x"))
        } else {
            match source {
                Some(value) => format!(": write `{value}`"),
                None => ": write the value alone".to_string(),
            }
        };
        format!(
            "`{callee}` answers the text of {what}, and the value itself is {what}{remedy}; the call wrote it in UTC (and as absent where it read none), where the value itself is kept as it is held"
        )
    }

    /// Whether `said` offers the fix: the value itself is wanted and may be
    /// had as it is.
    pub fn offers_fix(&self, absent_refused: bool) -> bool {
        !(absent_refused && is_maybe_absent(Some(&self.ty)))
    }

    /// Marks `diagnostic` for its fix, which the slot places (`place_fixes`).
    pub fn mark(&self, diagnostic: &mut Diagnostic, call: &Expression) {
        diagnostic.value_itself = Some(call.clone());
    }
}

const APPLIES: &str = ", so `listen-fire upgrade --all` applies it";

/// A call as lowered inside walk brackets reads a name as the edge's
/// property, outside them as a property; the two are the one call.
pub(crate) fn plain(e: &Expression) -> serde_json::Value {
    fn rename(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(map) => {
                if map.get("type").and_then(|t| t.as_str()) == Some("edge_property") {
                    map.insert("type".to_string(), "property".into());
                }
                map.values_mut().for_each(rename);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(rename),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(e).unwrap_or(serde_json::Value::Null);
    rename(&mut value);
    value
}

/// The fix of each diagnostic raised in `slot` (or in a block head's hops,
/// read as one) whose remedy is the value itself: the call written there
/// that lowers to the marked one, unwrapped, and the sentence naming
/// `--all` added. A call written more than once is placed only where every
/// occurrence was refused (each diagnostic takes one, in order), as the
/// diagnostics do not say which occurrence they are about.
pub fn place_fixes(slot: &ExprSlot, diagnostics: &mut [Diagnostic]) {
    if !diagnostics.iter().any(|d| d.value_itself.is_some()) {
        return;
    }
    let Ok(tree) = movement_parser::expr::parse_expression(&slot.raw) else { return };
    let src = Utf16::new(&slot.raw);
    let mut calls = Vec::new();
    one_argument_calls(&tree, &mut calls);
    let lowered: Vec<Option<serde_json::Value>> =
        calls.iter().map(|call| movement_parser::lowering::lower_expression(call, &slot.raw).ok().map(|e| plain(&e))).collect();
    let marks: Vec<Option<serde_json::Value>> = diagnostics.iter_mut().map(|d| d.value_itself.take().map(|m| plain(&m))).collect();
    let mut taken = vec![false; calls.len()];
    for (diagnostic, mark) in diagnostics.iter_mut().zip(&marks) {
        let Some(mark) = mark else { continue };
        let same = |i: usize| lowered[i].as_ref() == Some(mark);
        let written = (0..calls.len()).filter(|&i| same(i)).count();
        if written != marks.iter().flatten().filter(|m| *m == mark).count() {
            continue;
        }
        let Some(i) = (0..calls.len()).find(|&i| !taken[i] && same(i)) else { continue };
        taken[i] = true;
        let MExpr::Call { callee, args, at } = calls[i] else { continue };
        let Some(edits) = crate::families::typed_spelling::unwrapped(&src, (callee.at(), *at), &args[0].value) else { continue };
        let edits: Vec<serde_json::Value> =
            edits.into_iter().map(|(at, text)| serde_json::json!({ "span": crate::families::calls::span_of_extent(slot, at), "text": text })).collect();
        diagnostic.fix = Some(serde_json::json!({ "edits": edits }));
        diagnostic.message.push_str(APPLIES);
    }
}

fn one_argument_calls<'t>(e: &'t MExpr, into: &mut Vec<&'t MExpr>) {
    if let MExpr::Call { args, .. } = e
        && args.len() == 1
    {
        into.push(e);
    }
    for child in crate::families::calls::expression_children(e) {
        one_argument_calls(child, into);
    }
}

impl crate::checker::Checker<'_> {
    /// `slot`'s value as a value written as text whose value itself `fits`
    /// what is `wanted` there: the diagnostic `code` raises with `said`
    /// before what this rule says, its fix placed.
    pub fn value_itself_refusal(&self, slot: &ExprSlot, scope: crate::scope::ScopeId, (wanted, fits): (&Ty, &dyn Fn(&Ty) -> bool), (code, said): (&str, &str)) -> Option<Diagnostic> {
        let call = crate::slots::expression_of_slot(slot).ok()?;
        let env = self.typing_env(scope);
        let found = text_of(&call, &mut |e| crate::types::Typing::new(&env, slot.span).infer(e)).filter(|found| fits(strip_absent(&found.ty)))?;
        // The place refuses the value's absence unless its type takes
        // absence (a module's field typed so, a parameter `<date | null>`).
        let absent_refused = !is_maybe_absent(Some(wanted));
        let mut diagnostic = Diagnostic::error(code, format!("{said}: {}", found.said(absent_refused)), slot.span);
        if found.offers_fix(absent_refused) {
            found.mark(&mut diagnostic, &call);
        }
        place_fixes(slot, std::slice::from_mut(&mut diagnostic));
        Some(diagnostic)
    }
}
