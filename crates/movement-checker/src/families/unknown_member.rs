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

/// The checker's diagnostics without a lowering refusal of a call that the
/// spelling pass already said has no such member.
pub fn without_what_spelling_said(found: Vec<Diagnostic>, spelling: &[Diagnostic]) -> Vec<Diagnostic> {
    let said: Vec<Span> = spelling.iter().filter(|d| d.code == codes::V5_UNKNOWN_MEMBER).map(|d| d.span).collect();
    if said.is_empty() {
        return found;
    }
    found.into_iter().filter(|d| !(d.code == codes::EXPR_PARSE && d.message.contains(" has no function ") && said.iter().any(|at| within(*at, d.span)))).collect()
}
