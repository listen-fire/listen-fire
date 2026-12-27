//! A member a standard namespace does not have is one mistake. The spelling
//! pass says it once, as the author wrote it and with what the namespace has;
//! the lowering refuses the same call too, by the namespace's canonical name,
//! so that second refusal is withdrawn.

use crate::codes;
use crate::diagnostic::Diagnostic;
use movement_parser::ast::{Loc, Span};

fn at_or_after(a: Loc, b: Loc) -> bool {
    (a.line, a.col) >= (b.line, b.col)
}

fn within(inner: Span, outer: Span) -> bool {
    at_or_after(inner.start, outer.start) && at_or_after(outer.end, inner.start)
}

/// Whether `d` refuses a call a second time that the spelling pass has
/// said: by the family's canonical name (a namespace the lowering knows), by
/// the namespace as a name nothing binds (one it has no family for, such as
/// `Json`), or as a function nothing defines.
fn refuses_the_same_call(d: &Diagnostic) -> bool {
    match d.code.as_str() {
        codes::EXPR_PARSE => d.message.contains(" has no function "),
        codes::NAME_UNRESOLVED => movement_parser::surface::table::NAMESPACES.iter().any(|namespace| d.message.starts_with(&format!("Unknown name '{namespace}'"))),
        codes::FUNCTION_UNKNOWN => true,
        _ => false,
    }
}

/// The checker's diagnostics without a second refusal of a call that the
/// spelling pass already spoke for: a member the namespace has not, or a
/// namespace written in another letter case.
pub fn without_what_spelling_said(found: Vec<Diagnostic>, spelling: &[Diagnostic]) -> Vec<Diagnostic> {
    let said: Vec<Span> = spelling.iter().filter(|d| d.code == codes::V5_UNKNOWN_MEMBER || d.code == codes::V5_SPELLING).map(|d| d.span).collect();
    if said.is_empty() {
        return found;
    }
    found.into_iter().filter(|d| !(refuses_the_same_call(d) && said.iter().any(|at| within(*at, d.span)))).collect()
}
