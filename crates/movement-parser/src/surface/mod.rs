//! The language surface (plans/naming-rethink-2026-10-14/
//! 5_design.md): the everyday spelling outside walk brackets, read into the
//! canonical tree. `table` is the spelling table, `canonical` the rewrite of
//! a current-spelling expression into the canonical tree.
//!
//! The findings a parse gathers are AMBIENT for its length (`collecting`):
//! slot text is read at many places, and each reports into the one scope.

pub mod canonical;
pub mod phrase;
pub mod table;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashSet;

use serde::Serialize;

use crate::ast::{Loc, Span};
use crate::tree::At;
use crate::util::utf16::Utf16;

/// An old spelling: refused, with the exact rewrite.
pub const SPELLING_CODE: &str = "MOV_V5_SPELLING";
/// `Text.foo(…)`: a standard namespace has no such member.
pub const UNKNOWN_MEMBER_CODE: &str = "MOV_V5_UNKNOWN_MEMBER";
/// A current-spelling form the spelling rewrite cannot read yet (the spine's edge).
pub const NOT_YET_CODE: &str = "MOV_V5_NOT_YET";
/// ``import { `@lf/web` } from plugins``: an imported name no program can
/// write (a package's tag) bound without `as`, so nothing could call it.
pub const IMPORT_NEEDS_ALIAS_CODE: &str = "MOV_V5_IMPORT_NEEDS_ALIAS";

/// A finding inside one expression text; offsets are UTF-16 into it.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub code: &'static str,
    pub message: String,
    pub at: At,
    pub edits: Option<Vec<Edit>>,
    /// The bare name a call is written with, when the finding is about that
    /// name (`upper(x)`): it stands only where the program does not bind the
    /// name itself (§4.2, a call goes to what is in scope), which the
    /// checker, holding the scopes, decides.
    pub unless_bound: Option<String>,
    /// The fix provably keeps the program's meaning (`Fix::safe`).
    pub safe: bool,
    /// The fix keeps the meaning only where the program binds none of these
    /// names at the finding (an old `SORT` key read an outer variable of its
    /// name first): the checker, holding the scopes, unmarks it there.
    pub unsafe_if_bound: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub at: At,
    pub text: String,
}

/// A finding placed in the file: what `Program.spelling` carries and both
/// checkers report as a diagnostic, its fix in `DiagnosticFix`'s shape.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpellingFinding {
    pub code: String,
    pub message: String,
    pub span: Span,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub fix: Option<Fix>,
    /// See `Finding::unless_bound`; the span starts where the call does.
    #[serde(rename = "unlessBound", skip_serializing_if = "Option::is_none", default)]
    pub unless_bound: Option<String>,
    /// See `Finding::unsafe_if_bound`; the span starts where the call does.
    #[serde(rename = "unsafeIfBound", skip_serializing_if = "Vec::is_empty", default)]
    pub unsafe_if_bound: Vec<String>,
    /// A call with named arguments (they are positional): its
    /// arguments as written, for the checker to order by the callee's
    /// parameters. The finding stands only where the checker can.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub named: Option<NamedCall>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NamedCall {
    pub callee: String,
    pub args: Vec<NamedArg>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NamedArg {
    pub name: String,
    pub text: String,
    /// Where the argument's value starts.
    pub at: Loc,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fix {
    pub edits: Vec<SourceEdit>,
    /// Safe to apply without a person reading it: the rewrite provably keeps
    /// the program's meaning (its text reads into the tree the old text did).
    /// An explicit upgrade applies these, and lists the others unless asked
    /// to apply every fix.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub safe: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SourceEdit {
    pub span: Span,
    pub text: String,
}

/// What one parse has gathered.
#[derive(Default)]
struct Gathering {
    findings: Vec<SpellingFinding>,
    /// Each block closure read for its findings, by where it starts and its
    /// text. A block sits inside the slot of every call around it, so without
    /// this each level of nesting would read everything below it twice more.
    blocks_read: HashSet<(usize, usize, String)>,
    /// Where each `fire` read as the word of a `fire` statement or of a
    /// listen begins (line, column): no rename of a name called `fire`
    /// touches these (crate::fire_name).
    fire_keywords: HashSet<(usize, usize)>,
}

/// What one parse gathered: the old spellings, and where the word `fire` began a statement or a listen's function.
pub struct Gathered {
    pub findings: Vec<SpellingFinding>,
    pub fire_keywords: HashSet<(usize, usize)>,
}

thread_local! {
    static SCOPE: RefCell<Vec<Gathering>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f`, gathering the findings every slot read in it reports (the
/// statement parser's `parse_program`).
pub fn collecting<T>(f: impl FnOnce() -> T) -> (T, Gathered) {
    SCOPE.with(|s| s.borrow_mut().push(Gathering::default()));
    let out = f();
    let gathered = SCOPE.with(|s| s.borrow_mut().pop()).unwrap_or_default();
    (out, Gathered { findings: gathered.findings, fire_keywords: gathered.fire_keywords })
}

/// Notes that the word `fire` at `at` is a keyword, in the innermost collecting scope.
pub fn note_fire_keyword(at: Loc) {
    SCOPE.with(|s| {
        if let Some(gathering) = s.borrow_mut().last_mut() {
            gathering.fire_keywords.insert((at.line, at.col));
        }
    });
}

/// Records a finding in the innermost collecting scope, if there is one.
///
/// A finding already there is not recorded twice: a block closure's
/// statements are read both by the statement grammar (a call written as a
/// statement) and through the slot that call's expression is.
pub fn report(finding: SpellingFinding) {
    SCOPE.with(|s| {
        if let Some(gathering) = s.borrow_mut().last_mut()
            && !gathering.findings.contains(&finding)
        {
            gathering.findings.push(finding);
        }
    });
}

/// Whether a block closure is still to be read for its findings. A read does
/// nothing but report, so with no scope to report into there is nothing to
/// read, and a second read of the same text at the same place reports only
/// what `report` would drop.
fn first_read_of_block(text: &str, origin: Loc) -> bool {
    SCOPE.with(|s| s.borrow_mut().last_mut().is_some_and(|gathering| gathering.blocks_read.insert((origin.line, origin.col, text.to_string()))))
}

/// Reads a current-spelling expression into the canonical tree; the findings are where
/// its text spells something the old way.
pub fn canonicalize(tree: &mut crate::tree::MExpr, src: &Utf16) -> Vec<Finding> {
    let mut canon = canonical::Canon::new(src);
    canon.visit(tree, false);
    canon.findings
}

/// The findings of a slot's text, placed in the file: its text begins at
/// `start`. A text the grammar refuses has none; the checker reports why.
///
/// A block closure's statements inside the text are read here too, their
/// findings reported as they are read: the statement grammar reads them only
/// when the call they sit in is read (a nested call, long after the parse),
/// where no finding is gathered.
pub fn slot_findings(raw: &str, start: Loc) -> Vec<SpellingFinding> {
    let src = Utf16::new(raw);
    let Ok(mut tree) = crate::expr::parse_expression_raw(raw) else { return Vec::new() };
    let findings = canonicalize(&mut tree, &src);
    read_blocks(&tree, &src, start);
    findings.into_iter().map(|f| place(&f, &src, start)).collect()
}

fn read_blocks(e: &crate::tree::MExpr, src: &Utf16, start: Loc) {
    if let crate::tree::MExpr::Closure { body, .. } = e
        && let crate::tree::ClosureBody::Block { at } = body.as_ref()
    {
        let text = src.text(at.start, at.end);
        let origin = loc_in(src, start, at.start);
        if first_read_of_block(&text, origin) {
            crate::stmt::read_block_for_findings(&text, origin);
        }
    }
    crate::tree::shared::expr(e, &mut |child| read_blocks(child, src, start));
}

/// A finding at offsets into a text that starts at `start` in the file.
pub fn place(f: &Finding, src: &Utf16, start: Loc) -> SpellingFinding {
    let span = |at: At| Span { start: loc_in(src, start, at.start), end: loc_in(src, start, at.end) };
    SpellingFinding {
        code: f.code.to_string(),
        message: f.message.clone(),
        span: span(f.at),
        fix: f.edits.as_ref().map(|edits| Fix { edits: edits.iter().map(|e| SourceEdit { span: span(e.at), text: e.text.clone() }).collect(), safe: f.safe }),
        named: None,
        unless_bound: f.unless_bound.clone(),
        unsafe_if_bound: f.unsafe_if_bound.clone(),
    }
}

/// The file's line and UTF-16 column of `offset` into a text at `start`.
pub fn loc_in(src: &Utf16, start: Loc, offset: usize) -> Loc {
    let units = &src.units()[..offset.min(src.len())];
    match units.iter().rposition(|&u| u == b'\n' as u16) {
        None => Loc { line: start.line, col: start.col + units.len() },
        Some(nl) => {
            let lines = units.iter().filter(|&&u| u == b'\n' as u16).count();
            Loc { line: start.line + lines, col: units.len() - nl }
        }
    }
}
