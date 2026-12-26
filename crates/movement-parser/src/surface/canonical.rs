//! The current surface read into the canonical tree. An
//! expression is written in the everyday spelling (`Text.upper(x)`, `a && b`,
//! `c ? a : b`, `map(xs, f, settings)`); the tree every checker and engine
//! reads is the one the older language parses (`UPPER(x)`, `a AND b`, `IF … END`,
//! `MAP(xs, settings, f)`). This pass rewrites the first into the second, so
//! nothing downstream learns a second spelling, and reports every old
//! spelling it meets as a finding carrying the exact rewrite.
//!
//! It runs on a tree the grammar built, before lowering: a pure rewrite of
//! names and argument order. What it cannot rewrite without the checker's
//! knowledge (a callee's signature, a value's type) it reports as not yet
//! supported rather than guessing.

use crate::tree::{
    self, At, BinaryOp, Spelled, CallArg, ClosureBody, Hop, LiteralValue, MExpr, MapKey, MapMember, Name, Quote, StringPart, TypeExpr, UnaryOp,
};
use crate::lowering;
use crate::util::utf16::Utf16;

use super::table::{self, Shape, Spelling};
use super::{Edit, Finding, NOT_YET_CODE, SETTINGS_CODE, SPELLING_CODE, UNKNOWN_MEMBER_CODE};

/// A retired `IN` inside walk brackets, the call left to the right side's
/// type (checker typed_spelling `membership`).
const RETIRED_IN: &str = "the retired spelling `IN` is written `List.includes(xs, v)` for a list and `Text.includes(t, v)` for text";

pub struct Canon<'s> {
    src: &'s Utf16,
    pub findings: Vec<Finding>,
}

fn hole() -> MExpr {
    MExpr::Literal { value: LiteralValue::Null(()), at: At { start: 0, end: 0 } }
}

fn take(e: &mut MExpr) -> MExpr {
    std::mem::replace(e, hole())
}

fn name_expr(text: &str, at: At) -> MExpr {
    MExpr::Name { name: Name { text: text.to_string(), quoted: false, at }, at, field: false }
}

/// The canonical callee for a row: `UPPER` is a name, `DATE.TODAY` a member.
fn canonical_callee(canonical: &str, at: At) -> MExpr {
    match canonical.split_once('.') {
        Some((ns, member)) => MExpr::Member {
            object: Box::new(name_expr(ns, at)),
            property: Name { text: member.to_string(), quoted: false, at },
            optional: false,
            at,
        },
        None => name_expr(canonical, at),
    }
}

/// A field name as source: bare when it can be, backticked otherwise.
fn field_source(name: &str) -> String {
    if is_ident(name) {
        name.to_string()
    } else {
        format!("`{}`", name.replace('`', "\\`"))
    }
}

fn is_ident(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A hop's WHERE and ORDER BY read its record's fields
/// through its alias (`c.Name`, design §2.5); the canonical tree reads them
/// bare, as the older language wrote them, so the gates and the pushdown see the
/// field they always saw. The bare name keeps the alias read's extent and is
/// marked as only ever the field (`MExpr::Name::field`), so neither a checker
/// nor an engine reads it as a variable of the same name; a name written bare
/// is an outer variable from 5 (refused when it is not one). A walk nested in
/// the WHERE keeps its own hops' reads: a bare name there is ITS record's
/// field. A read on past the field (`c.Current.Stage`, through a record the
/// field holds) keeps its alias: it reads the record's field, then a member
/// of what it holds, which no bare name says.
fn through_alias(e: &mut MExpr, alias: &str) {
    if let MExpr::Member { object, .. } = e
        && matches!(object.as_ref(), MExpr::Member { object, .. } if matches!(object.as_ref(), MExpr::Name { name, .. } if name.text == alias && !name.quoted))
    {
        return;
    }
    if let MExpr::Member { object, property, at, .. } = e
        && matches!(object.as_ref(), MExpr::Name { name, .. } if name.text == alias && !name.quoted)
    {
        *e = MExpr::Name { name: Name { text: property.text.clone(), quoted: property.quoted, at: *at }, at: *at, field: true };
        return;
    }
    match e {
        MExpr::Path { root, .. } => {
            if let Some(root) = root {
                through_alias(root, alias);
            }
        }
        MExpr::Where { source, .. } => through_alias(source, alias),
        _ => tree::exclusive::expr(e, &mut |child| through_alias(child, alias)),
    }
}

/// The `!` an expression tighter than `&&` begins with, when the older language
/// would have read that `!` over the whole of it.
fn bang_on_left(e: &MExpr) -> Option<At> {
    let left = match e {
        MExpr::Binary { op: BinaryOp::And | BinaryOp::Or | BinaryOp::Coalesce, .. } => return None,
        MExpr::Binary { left, .. } => left,
        MExpr::Is { subject, .. } => subject,
        MExpr::Within { operand, .. } | MExpr::Exists { operand, .. } => operand,
        _ => return None,
    };
    let mut first = left.as_ref();
    loop {
        first = match first {
            MExpr::Unary { op: UnaryOp::Not, at, .. } => {
                return (at.start == e.at().start && at.end > at.start).then_some(*at);
            }
            MExpr::Binary { op: BinaryOp::And | BinaryOp::Or | BinaryOp::Coalesce, .. } => return None,
            MExpr::Binary { left, .. } => left,
            MExpr::Is { subject, .. } => subject,
            MExpr::Within { operand, .. } | MExpr::Exists { operand, .. } => operand,
            _ => return None,
        };
    }
}

/// How `sort(…)` reads (`Canon::sort_key`).
enum SortReading {
    /// `SORT(xs)` or `SORT(xs, DESC)`: plain values by themselves.
    Plain,
    /// `SORTBY(xs, settings, f)`: by a function key.
    ByFunction,
    /// A keyless sort whose settings are not `{ order: "asc" }` or `{
    /// order: "desc" }` written in place: read as the sort with no settings,
    /// the record at `at` refused.
    SettingsRefused { at: At },
}

/// `(x) => x`: the member itself.
fn is_identity(e: &MExpr) -> bool {
    let MExpr::Closure { params, body, .. } = e else { return false };
    let [param] = params.as_slice() else { return false };
    matches!(body.as_ref(), ClosureBody::Expr { expr } if matches!(expr, MExpr::Name { name, .. } if name.text == param.name.text && !name.quoted))
}

fn is_walk(e: &MExpr) -> bool {
    matches!(e, MExpr::Path { .. } | MExpr::Where { .. })
}

/// A name, a field read off one, or one read at a literal index (`x`,
/// `x.F`, `c.Current.Stage`, `l[1]`, `d["a"].Stage`): what `exists(…)` asks
/// the presence of, besides a walk.
fn is_value_read(e: &MExpr) -> bool {
    match e {
        MExpr::Name { .. } => true,
        MExpr::Member { object, .. } => is_value_read(object),
        _ => literal_index(e).is_some(),
    }
}

/// `l[1]`, `d["a"]`: a name read at a literal index, as this pass writes an
/// index read (`AT(l, 1)`); the name it is read off. A call's result is
/// not one: each call may answer differently.
pub(crate) fn literal_index(e: &MExpr) -> Option<&Name> {
    let MExpr::Call { callee, args, .. } = e else { return None };
    let (MExpr::Name { name: at, .. }, [object, index]) = (callee.as_ref(), args.as_slice()) else { return None };
    let literal = match &index.value {
        MExpr::Literal { value, .. } => matches!(value, LiteralValue::Number(_)),
        MExpr::String { parts, .. } => parts.iter().all(|p| matches!(p, StringPart::Text(_))),
        _ => false,
    };
    match &object.value {
        MExpr::Name { name, .. } if at.text == "AT" && !at.quoted && literal => Some(name),
        _ => None,
    }
}

fn is_primary(e: &MExpr) -> bool {
    matches!(
        e,
        MExpr::Literal { .. }
            | MExpr::String { .. }
            | MExpr::Name { .. }
            | MExpr::Special { .. }
            | MExpr::Paren { .. }
            | MExpr::List { .. }
            | MExpr::Map { .. }
            | MExpr::Member { .. }
            | MExpr::Index { .. }
            | MExpr::Call { .. }
    )
}

impl<'s> Canon<'s> {
    pub fn new(src: &'s Utf16) -> Self {
        Canon { src, findings: Vec::new() }
    }

    fn text(&self, at: At) -> String {
        self.src.text(at.start, at.end)
    }

    /// `at` is the whole text, or all that is inside a pair of parentheses
    /// (an `if` condition a group, a call's one argument): a
    /// rewrite there needs no parentheses of its own.
    fn whole(&self, at: At) -> bool {
        let before = self.text(At { start: 0, end: at.start });
        let after = self.text(At { start: at.end, end: self.src.len() });
        let (before, after) = (before.trim(), after.trim());
        (before.is_empty() && after.is_empty()) || (before.ends_with('(') && after.starts_with(')'))
    }

    /// `text`, parenthesised unless it is the whole expression.
    fn grouped(&self, at: At, text: String) -> String {
        if self.whole(at) { text } else { format!("({text})") }
    }

    /// An old spelling whose rewrite reads into the tree the old one did.
    fn old(&mut self, at: At, message: String, edit: Option<Edit>) {
        self.old_kept(at, message, edit, true);
    }

    /// An old spelling, `safe` saying whether its rewrite provably keeps the
    /// meaning (`Fix::safe`).
    fn old_kept(&mut self, at: At, message: String, edit: Option<Edit>, safe: bool) {
        self.findings.push(Finding { code: SPELLING_CODE, message, at, edits: edit.map(|e| vec![e]), unless_bound: None, safe, unsafe_if_bound: Vec::new() });
    }

    fn not_yet(&mut self, at: At, message: String) {
        self.findings.push(Finding { code: NOT_YET_CODE, message, at, edits: None, unless_bound: None, safe: false, unsafe_if_bound: Vec::new() });
    }

    pub fn visit(&mut self, e: &mut MExpr, in_walk: bool) {
        match e {
            MExpr::Path { root, hops, .. } => {
                if let Some(root) = root {
                    self.visit(root, in_walk);
                }
                for hop in hops {
                    self.hop(hop, in_walk);
                    if let Some(alias) = &hop.alias {
                        if let Some(w) = &mut hop.where_ {
                            through_alias(w, &alias.text);
                        }
                        if let Some(order) = &mut hop.order_by {
                            through_alias(&mut order.key, &alias.text);
                        }
                    }
                }
            }
            // A test's hop is walk brackets as a walk's is, so its WHERE is
            // spelled as a walk's. Its alias reads are kept: the checker
            // narrows the arm by them, and the engine binds the alias.
            MExpr::Is { subject, type_, .. } => {
                self.visit(subject, in_walk);
                self.type_hops(type_, in_walk);
            }
            MExpr::Where { source, predicate, .. } => {
                self.visit(source, in_walk);
                self.visit(predicate, true);
            }
            _ => tree::exclusive::expr(e, &mut |child| self.visit(child, in_walk)),
        }
        self.negation_reach(e);
        if in_walk { self.inside_walk(e) } else { self.outside_walk(e) }
    }

    /// A hop's WHERE and ORDER BY key are inside walk brackets; its settings
    /// are spelled as where the walk is written.
    fn hop(&mut self, hop: &mut Hop, in_walk: bool) {
        let own = hop.alias.as_ref().map(|a| a.text.as_str());
        if let Some(w) = &mut hop.where_ {
            self.visit(w, true);
            self.retired_in(w, own);
        }
        if let Some(config) = &mut hop.config {
            for member in &mut config.entries {
                match member {
                    MapMember::Entry { value, .. } => self.visit(value, in_walk),
                    MapMember::Spread(s) => self.visit(&mut s.expr, in_walk),
                }
            }
        }
        if let Some(order) = &mut hop.order_by {
            self.visit(&mut order.key, true);
            self.retired_in(&order.key, own);
        }
    }

    fn type_hops(&mut self, t: &mut TypeExpr, in_walk: bool) {
        match t {
            TypeExpr::Named { hops, .. } => {
                for hop in hops {
                    self.hop(hop, in_walk);
                }
            }
            TypeExpr::Record { members, .. } => {
                for member in members {
                    self.type_hops(&mut member.type_, in_walk);
                }
            }
            TypeExpr::Union { members, .. } => {
                for member in members {
                    self.type_hops(member, in_walk);
                }
            }
            TypeExpr::Literal { .. } => {}
        }
    }

    // ── `!` binds as TypeScript's unary operator ──

    /// `!a == b` is `(!a) == b`; the older language reads the `!`
    /// over the whole comparison, `!(a == b)`. The meaning changed, not the
    /// spelling, so the text is refused and the fix writes the old reading
    /// out: an upgrade keeps what the movement did, and a new author writes
    /// the parentheses they mean. The outermost expression the old `!` would
    /// have reached carries the finding (it is visited after the inner ones).
    fn negation_reach(&mut self, e: &MExpr) {
        let Some(bang) = bang_on_left(e) else { return };
        let at = e.at();
        let rest = self.text(At { start: bang.start + 1, end: at.end });
        let message = format!(
            "`!` applies to the operand beside it: `{}` is `(!{}) …`, where the older reading was `!({})` — write the parentheses",
            self.text(at),
            self.text(At { start: bang.start + 1, end: bang.end }).trim_start(),
            rest.trim_start()
        );
        let finding = Finding { code: SPELLING_CODE, message, at, edits: Some(vec![Edit { at, text: format!("!({})", rest.trim_start()) }]), unless_bound: None, safe: true, unsafe_if_bound: Vec::new() };
        let same_bang = |f: &Finding| f.code == SPELLING_CODE && f.at.start == bang.start && f.message.starts_with("`!`");
        match self.findings.iter_mut().find(|f| same_bang(f)) {
            Some(inner) => *inner = finding,
            None => self.findings.push(finding),
        }
    }

    // ── Inside walk brackets: the everyday spelling, as outside; a CAPS walk word is retired ──

    /// `CONTAINS` is retired inside walk brackets as outside them. Whether
    /// the left side is text or a list decides the call, and only the
    /// checker can tell (checker typed_spelling `membership`), so this
    /// finding names both and fixes nothing.
    fn retired_contains(&mut self, at: At) {
        self.old_kept(at, "the retired spelling `CONTAINS` is written `Text.includes(t, v)` for text and `List.includes(xs, v)` for a list".into(), None, false);
    }

    /// Inside walk brackets `IN` keeps one shape: a field of the hop's record
    /// on the left (`d.Stage`, `d.Meta.Stage`) against a list that reads
    /// nothing off that record (`d.Stage IN ["Won", "Lost"]`). Any other is
    /// retired for `List.includes(xs, v)` or `Text.includes(t, v)`, by what
    /// the right side is, which only the checker can tell
    /// (checker typed_spelling `membership`): this finding names both and
    /// fixes nothing, so a right side of no known type is never rewritten.
    /// Read before the alias reads are made the bare field (`through_alias`
    /// runs after), so it takes `own` for both spellings of the hop's own
    /// record, as an `IS` test's WHERE, which keeps its alias reads, needs; a
    /// walk nested here is read by its own hops.
    fn retired_in(&mut self, e: &MExpr, own: Option<&str>) {
        match e {
            MExpr::Binary { op: BinaryOp::In, left, right, at, spelled: Spelled::Operator } => {
                if !lowering::is_own_field(left, own) || lowering::reads_own_record(right, own) {
                    self.old_kept(*at, RETIRED_IN.into(), None, false);
                }
                self.retired_in(left, own);
                self.retired_in(right, own);
            }
            MExpr::Path { root, .. } => {
                if let Some(root) = root {
                    self.retired_in(root, own);
                }
            }
            MExpr::Where { source, .. } => self.retired_in(source, own),
            _ => tree::shared::expr(e, &mut |child| self.retired_in(child, own)),
        }
    }

    fn inside_walk(&mut self, e: &mut MExpr) {
        if let MExpr::Binary { op: BinaryOp::Contains, at, spelled: Spelled::Operator, .. } = e {
            self.retired_contains(*at);
            return;
        }
        let call_at = e.at();
        let MExpr::Call { callee, .. } = e else { return };
        // `LOWER(x)` (any letter case), the walk word 0.14 read here, is
        // written as outside the brackets (0.15). It reads into the tree it
        // always did, so the fix is safe.
        if let MExpr::Name { name, at, .. } = callee.as_ref()
            && !name.quoted
            && let Some((_, everyday)) = table::WALK_CAPS.iter().find(|(caps, everyday)| caps.eq_ignore_ascii_case(&name.text) && name.text != *everyday)
            // A retired everyday name is never offered: the walk word is
            // refused as that retired call is, below.
            && !table::by_current(everyday).is_some_and(|row| row.retired)
        {
            let (at, written) = (*at, name.text.clone());
            let message = format!("inside walk brackets `{written}` is written `{everyday}`, as it is outside them");
            self.old(at, message, Some(Edit { at, text: everyday.to_string() }));
            if let Some(finding) = self.findings.last_mut() {
                finding.unless_bound = Some(written);
            }
            return;
        }
        // `SUM(o.Scores)` (any letter case): a retired built-in's canonical
        // name, refused here as outside the brackets.
        if let MExpr::Name { name, .. } = callee.as_ref()
            && !name.quoted
            && let Some(row) = table::by_canonical(&name.text).filter(|row| row.retired)
        {
            let written = name.text.clone();
            self.retired_as_old(row, &written, e);
            if let Some(finding) = self.findings.last_mut() {
                finding.unless_bound = Some(written.clone());
            }
            // `sort(o.Scores, { order: "desc" })` reads as outside the
            // brackets, so the typed rewrite judges it as there.
            if self.reads_as_current(row, &written, e) {
                self.rewrite(row, e);
            }
            return;
        }
        let MExpr::Member { object, property, at, optional: false } = callee.as_ref() else { return };
        let MExpr::Name { name: ns, .. } = object.as_ref() else { return };
        let written = format!("{}.{}", ns.text, property.text);
        // `Text.lower(x)` reads into the walk word's tree, as the lowering
        // and every adapter that pushes a predicate down have always read it.
        if let Some((caps, _)) = table::WALK_CAPS.iter().find(|(_, everyday)| *everyday == written) {
            if let Some(row) = table::by_current(&written).filter(|row| row.retired) {
                self.retired(row, &written, call_at);
            }
            **callee = canonical_callee(caps, *at);
            return;
        }
        // `Text.includes(t, v)` and `List.includes(xs, v)` read inside the
        // brackets as they read outside: the `t CONTAINS v` and `v IN xs`
        // written there. So does any other namespaced built-in whose call
        // keeps its shape (`Text.regexExtract(m.From, "@(.+)$", 1)`), and a
        // typed sort (`Number.sort(o.Scores, { order: "desc" })`).
        let reads_here = |row: &&Spelling| matches!(row.shape, Shape::Contains | Shape::ListIncludes | Shape::Same) || (row.shape == Shape::SortKey && table::is_typed_sort(row.canonical));
        match table::by_current(&written) {
            Some(row) if reads_here(&row) => {
                if row.retired {
                    self.retired(row, &written, e.at());
                }
                self.rewrite(row, e);
            }
            Some(_) => {}
            // `number.sum(o.Scores)`, `list.sum(o.Data)`: no current spelling
            // as written, refused as outside the brackets.
            None if !ns.quoted && !property.quoted => self.not_current(e, &written),
            None => {}
        }
    }

    // ── Outside walk brackets: the everyday spelling ──

    fn outside_walk(&mut self, e: &mut MExpr) {
        match e {
            MExpr::Literal { value: LiteralValue::Bool(_) | LiteralValue::Null(()), at } => {
                let written = self.text(*at);
                let lower = written.to_ascii_lowercase();
                if written != lower {
                    self.old(*at, format!("`{written}` is written `{lower}`"), Some(Edit { at: *at, text: lower }));
                }
            }
            MExpr::Binary { op, left, right, at, .. } => {
                let (left_at, right_at, whole) = (left.at(), right.at(), *at);
                self.binary(*op, left_at, right_at, whole);
            }
            MExpr::Unary { op: UnaryOp::Not, operand, at } => {
                let written = self.text(*at);
                if written.get(..3).is_some_and(|w| w.eq_ignore_ascii_case("NOT")) {
                    let operand_text = self.text(operand.at());
                    let text = if is_primary(operand) { format!("!{operand_text}") } else { format!("!({operand_text})") };
                    self.old(*at, "`NOT` is written `!` outside walk brackets".into(), Some(Edit { at: *at, text }));
                }
            }
            MExpr::If { condition, then, else_, at } => {
                let written = self.text(*at);
                if written.get(..2).is_some_and(|w| w.eq_ignore_ascii_case("IF")) {
                    let otherwise = else_.as_ref().map_or_else(|| "null".to_string(), |x| self.text(x.at()));
                    let text = self.grouped(*at, format!("{} ? {} : {otherwise}", self.text(condition.at()), self.text(then.at())));
                    self.old(*at, "`IF … THEN … ELSE … END` is written `c ? a : b`".into(), Some(Edit { at: *at, text }));
                }
            }
            MExpr::Is { subject, at, .. } => {
                let after = At { start: subject.at().end, end: at.end };
                let gap = self.text(after);
                let lead = gap.len() - gap.trim_start().len();
                if let Some(word) = gap.trim_start().get(..2)
                    && word != "is"
                    && word.eq_ignore_ascii_case("is")
                {
                    let start = after.start + gap[..lead].encode_utf16().count();
                    let word_at = At { start, end: start + 2 };
                    self.old(word_at, format!("`{word}` is written `is`"), Some(Edit { at: word_at, text: "is".into() }));
                }
            }
            MExpr::Index { object, index, at } => {
                let call = MExpr::Call {
                    callee: Box::new(name_expr("AT", At { start: at.start, end: at.start })),
                    args: vec![CallArg { name: None, value: take(object) }, CallArg { name: None, value: take(index) }],
                    at: *at,
                };
                *e = call;
            }
            MExpr::Call { callee, .. } => {
                // A finding about a bare callee's name stands only where the
                // program does not bind that name (§4.2).
                let bare = match callee.as_ref() {
                    MExpr::Name { name, .. } if !name.quoted => Some(name.text.clone()),
                    _ => None,
                };
                let before = self.findings.len();
                self.call(e);
                for finding in &mut self.findings[before..] {
                    finding.unless_bound.clone_from(&bare);
                }
            }
            _ => {}
        }
    }

    fn binary(&mut self, op: BinaryOp, left: At, right: At, whole: At) {
        let gap_at = At { start: left.end, end: right.start };
        let gap = self.text(gap_at);
        let word = gap.trim();
        let lead = gap.len() - gap.trim_start().len();
        let word_start = gap_at.start + gap[..lead].encode_utf16().count();
        let word_at = At { start: word_start, end: word_start + word.encode_utf16().count() };
        match op {
            BinaryOp::And | BinaryOp::Or => {
                let new = if op == BinaryOp::And { "&&" } else { "||" };
                if word != new {
                    self.old(word_at, format!("`{word}` is written `{new}` outside walk brackets"), Some(Edit { at: word_at, text: new.into() }));
                }
            }
            // Whether the side that holds is text or a list decides the
            // call, and only the checker can tell (checker typed_spelling
            // `membership`, which fixes it where it knows): this finding names
            // both and fixes nothing, so a side of no known type is never
            // rewritten.
            BinaryOp::Contains if word.eq_ignore_ascii_case("CONTAINS") => {
                self.old_kept(whole, "the retired spelling `CONTAINS` is written `Text.includes(t, v)` for text and `List.includes(xs, v)` for a list".into(), None, false);
            }
            BinaryOp::In if word.eq_ignore_ascii_case("IN") => self.old_kept(whole, RETIRED_IN.into(), None, false),
            _ => {}
        }
    }

    fn call(&mut self, e: &mut MExpr) {
        let MExpr::Call { callee, args, at } = e else { return };
        let at = *at;
        let callee_at = callee.at();
        let written = match callee.as_ref() {
            MExpr::Name { name, .. } if !name.quoted => Some(name.text.clone()),
            MExpr::Member { object, property, .. } => match object.as_ref() {
                MExpr::Name { name, .. } if !name.quoted && !property.quoted => Some(format!("{}.{}", name.text, property.text)),
                _ => None,
            },
            _ => None,
        };
        let Some(written) = written else { return };

        // A PDF is not a file kind: `@lf/pdf` draws it. The old
        // spelling's finding is this one alone; the current spelling's call is still
        // read into the canonical tree below.
        if (written == "File.from" || written == "FILE") && self.is_pdf_file(args) {
            self.pdf_plugin(args, at);
            if written == "FILE" {
                return;
            }
        }
        // A current spelling, exactly as written: read into the canonical call.
        if let Some(row) = table::by_current(&written) {
            if row.retired {
                self.retired(row, &written, at);
            }
            if self.is_old_shape(row, args) {
                self.old_call(row, &written, args, at, callee_at);
                return;
            }
            self.rewrite(row, e);
            return;
        }
        self.not_current(e, &written);
    }

    /// A call named by no current spelling as written: a namespace's member
    /// it does not hold, an old spelling, or a current one in the wrong
    /// letter case. Read alike inside walk brackets and outside them.
    fn not_current(&mut self, e: &mut MExpr, written: &str) {
        let MExpr::Call { callee, args, at } = e else { return };
        let (at, callee_at) = (*at, callee.at());
        // A namespace the language holds, with no such member.
        if let Some((ns, member)) = written.split_once('.')
            && table::NAMESPACES.contains(&ns)
        {
            let meant = table::meant(written);
            let has = table::members_of(ns).iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", ");
            let message = match meant {
                Some(meant) => format!("`{ns}` has no member `{member}` — {} (its members: {has})", meant.hint()),
                None => format!("`{ns}` has no member `{member}` (its members: {has})"),
            };
            let edits = meant.filter(|m| m.takes(args.len())).map(|m| vec![Edit { at: callee_at, text: m.current.to_string() }]);
            // A did-you-mean is a guess at what was meant, never safe.
            self.findings.push(Finding { code: UNKNOWN_MEMBER_CODE, message, at: callee_at, edits, unless_bound: None, safe: false, unsafe_if_bound: Vec::new() });
            return;
        }
        // An old spelling: refused with its rewrite.
        if let Some(row) = table::by_canonical(written) {
            if row.retired {
                self.retired_as_old(row, written, e);
                if self.reads_as_current(row, written, e) {
                    self.rewrite(row, e);
                }
            } else {
                self.old_call(row, written, args, at, callee_at);
            }
            return;
        }
        // A core word or a namespace in the wrong letter case.
        if let Some(row) = table::SPELLINGS.iter().find(|s| !s.old_only && s.current.eq_ignore_ascii_case(written)) {
            // `list.sum(xs)` is the retired `List.sum`: its own refusal, read
            // into the tree that names it so the checker can type it, never
            // a rename to the retired name.
            if row.retired {
                self.retired(row, written, at);
                self.rewrite(row, e);
                return;
            }
            let message = format!("`{written}` — did you mean `{}`?", row.current);
            self.old(callee_at, message, Some(Edit { at: callee_at, text: row.current.to_string() }));
        }
    }

    /// Whether a retired spelling written `written` reads into the tree its
    /// current spelling does: `sort(…)` always; `Sort(…)` and `SORT(…)` (its
    /// letter case, or the tree's name) where nothing after the list is a
    /// word, which `SORT(xs, DESC)` and `SORT(xs, Name)` (a field key) read
    /// as the older language did. A second tree name (`SORTBY`) never: it
    /// is the tree.
    fn reads_as_current(&self, row: &Spelling, written: &str, e: &MExpr) -> bool {
        let MExpr::Call { args, .. } = e else { return false };
        if row.old_only || !written.eq_ignore_ascii_case(row.current) {
            return false;
        }
        written == row.current || args.iter().skip(1).all(|a| matches!(a.value, MExpr::Map { .. } | MExpr::Closure { .. }))
    }

    /// A retired spelling, refused at the whole call with no rewrite: which
    /// function it is now depends on its argument's type, which the checker
    /// knows and rewrites this finding with (`retired_message`).
    fn retired(&mut self, row: &Spelling, written: &str, at: At) {
        if !row.removed {
            self.old_kept(at, table::retired_message(row, written), None, false);
        }
    }

    /// A retired call that is no current spelling as written: refused by
    /// name, read as the older language read it. Its fix is the checker's
    /// (`sort_arguments` writes a sort's arguments for it); an older field
    /// key read an outer variable of its name first, and that fix reads the
    /// member's field, the same only where no such variable is in scope (nor
    /// one the parameter `r` would hide), which the checker decides.
    fn retired_as_old(&mut self, row: &Spelling, written: &str, e: &MExpr) {
        self.retired(row, written, e.at());
        if let MExpr::Call { args, .. } = e
            && row.canonical.eq_ignore_ascii_case("SORT")
            && let Some(SortArguments { key: Some(key), .. }) = sort_arguments(args, self.src)
            && let Some(finding) = self.findings.last_mut()
        {
            finding.unsafe_if_bound = vec![key.field.text.clone(), key.param.to_string()];
        }
    }

    /// A current-spelling name written with the old call's arguments (`callback(f(x))`,
    /// `exists(value)`): the name is right, the shape is not.
    fn is_old_shape(&self, row: &Spelling, args: &[CallArg]) -> bool {
        match row.shape {
            Shape::CallbackClosure => args.first().is_some_and(|a| !matches!(a.value, MExpr::Closure { .. })),
            Shape::ExistsWalk => args.first().is_some_and(|a| !is_walk(&a.value) && !is_value_read(&a.value)),
            _ => false,
        }
    }

    /// `File.from(text, "pdf")`: the kind written as the literal `"pdf"`.
    fn is_pdf_file(&self, args: &[CallArg]) -> bool {
        args.len() == 2 && matches!(self.arg_text(args, 1).trim(), "\"pdf\"" | "'pdf'")
    }

    /// A PDF is the `@lf/pdf` plugin's: `pdf.render(text)`.
    /// The rewrite is not marked safe, because the program must also import the
    /// package, which an expression's edit cannot add.
    fn pdf_plugin(&mut self, args: &[CallArg], at: At) {
        let text = self.arg_text(args, 0);
        let message = "a PDF is drawn by the `@lf/pdf` plugin: `pdf.render(text)`, with ``import { `@lf/pdf` as pdf } from plugins``".to_string();
        let edit = Edit { at, text: format!("pdf.render({text})") };
        self.findings.push(Finding { code: SPELLING_CODE, message, at, edits: Some(vec![edit]), unless_bound: None, safe: false, unsafe_if_bound: Vec::new() });
    }

    fn arg_text(&self, args: &[CallArg], i: usize) -> String {
        args.get(i).map(|a| self.text(a.value.at())).unwrap_or_default()
    }

    /// The finding for an old spelling, with the rewrite its shape gives.
    fn old_call(&mut self, row: &Spelling, written: &str, args: &[CallArg], at: At, callee_at: At) {
        let a = |i: usize| self.arg_text(args, i);
        let rename = Edit { at: callee_at, text: row.current.to_string() };
        let (message, edit) = match row.shape {
            Shape::Same | Shape::Contains | Shape::ListIncludes => {
                let asked = row.did.map(|did| format!("; the old call {did}, so `listen-fire upgrade --all` applies it")).unwrap_or_default();
                // A bare name two namespaces now hold (`last`: `Text.last`, `List.last`) names each.
                let holding = table::holding(written);
                let now = if holding.len() > 1 && holding.contains(&row.current) {
                    format!("{}: write the one that takes this value", holding.iter().map(|form| format!("`{form}`")).collect::<Vec<_>>().join(" or "))
                } else {
                    format!("`{}`", row.current)
                };
                (format!("the retired spelling `{written}` is written {now}{asked}"), Some(rename))
            }
            Shape::SettingsLast if args.len() == 3 => {
                (format!("`{written}` is written `{}`, its settings last", row.current), Some(Edit { at, text: format!("{}({}, {}, {})", row.current, a(0), a(2), a(1)) }))
            }
            Shape::SettingsLast => (format!("`{written}` is written `{}`", row.current), Some(rename)),
            Shape::ReduceOrder if args.len() == 3 => (
                format!("`{written}` is written `{}`, its function before its start", row.current),
                Some(Edit { at, text: format!("{}({}, {}, {})", row.current, a(0), a(2), a(1)) }),
            ),
            Shape::ReduceOrder => (format!("`{written}` is written `{}`", row.current), Some(rename)),
            Shape::SecondBeforeFunction if args.len() == 4 => (
                format!("`{written}` is written `{}`, its function third", row.current),
                Some(Edit { at, text: format!("{}({}, {}, {}, {})", row.current, a(0), a(1), a(3), a(2)) }),
            ),
            Shape::SecondBeforeFunction => (format!("`{written}` is written `{}`", row.current), Some(rename)),
            // The retired `sort` alone has this shape: refused by name
            // (`retired`), its arguments rewritten by `sort_arguments`.
            Shape::SortKey => (table::retired_message(row, written), None),
            // `ai` alone has this shape, and it is removed
            // (`Spelling::removed`): never renamed to.
            Shape::AiTier => (table::retired_message(row, written), None),
            Shape::CallbackClosure => (
                "the retired spelling `callback(f(x))` is written `callback(() => f(x))`".into(),
                Some(Edit { at, text: format!("callback(() => {})", a(0)) }),
            ),
            Shape::JsonStringify => {
                let format = args.get(1).map(|f| self.text(f.value.at()).trim_matches(['"', '\'']).to_ascii_uppercase());
                let message = format!("`{written}` is written `{}`", row.current);
                if format.as_deref() == Some("JSON") { (message, Some(Edit { at, text: format!("{}({})", row.current, a(0)) })) } else { (message, None) }
            }
            Shape::NullTest => (
                format!("the retired spelling `{written}(x)` is written `x == null`"),
                Some(Edit { at, text: self.grouped(at, format!("{} == null", a(0))) }),
            ),
            // Always `x[k]`, which reads back into `AT(x, k)`: `x.k` is a
            // field read, which on a record answers where `AT` refused, and
            // whether `x` is a record only the checker knows. The object is
            // parenthesised unless it is a primary (`a + b[0]` is not
            // `AT(a + b, 0)`).
            Shape::Index => {
                let object = match args.first() {
                    Some(o) if !is_primary(&o.value) => format!("({})", a(0)),
                    _ => a(0),
                };
                let text = format!("{object}[{}]", a(1));
                (format!("the retired spelling `{written}(x, i)` is written `x[i]`"), Some(Edit { at, text }))
            }
            Shape::ExistsWalk => match args.first() {
                Some(arg) if is_walk(&arg.value) => (format!("`{written}` is written `exists`"), Some(rename)),
                _ => (
                    "`exists` takes a walk, a name, or a field or literal index read off one (`exists(x.F)`, `exists(l[1])`); any other value's presence is written `… != null`".into(),
                    Some(Edit { at, text: self.grouped(at, format!("{} != null", a(0))) }),
                ),
            },
        };
        // Proved only where the rewrite reads into the old tree. Not proved:
        // `== null` / `!= null` (a comparison where the old text was a call,
        // which the engines answer alike only for what sem1 pinned).
        let safe = match row.shape {
            Shape::NullTest => false,
            Shape::ExistsWalk => args.first().is_some_and(|arg| is_walk(&arg.value)),
            _ => row.did.is_none(),
        };
        self.findings.push(Finding { code: SPELLING_CODE, message, at, edits: edit.map(|e| vec![e]), unless_bound: None, safe, unsafe_if_bound: Vec::new() });
    }

    /// Reads a current-spelling call into the canonical one.
    fn rewrite(&mut self, row: &Spelling, e: &mut MExpr) {
        let MExpr::Call { callee, args, at } = e else { return };
        let at = *at;
        let callee_at = callee.at();
        match row.shape {
            Shape::Contains => {
                if args.len() != 2 {
                    return;
                }
                let right = args.pop().unwrap().value;
                let left = args.pop().unwrap().value;
                *e = MExpr::Binary { op: BinaryOp::Contains, left: Box::new(left), right: Box::new(right), at, spelled: Spelled::Call };
                return;
            }
            Shape::ListIncludes => {
                if args.len() != 2 {
                    return;
                }
                let value = args.pop().unwrap().value;
                let list = args.pop().unwrap().value;
                *e = MExpr::Binary { op: BinaryOp::In, left: Box::new(value), right: Box::new(list), at, spelled: Spelled::Call };
                return;
            }
            Shape::SettingsLast | Shape::ReduceOrder if args.len() == 3 => args.swap(1, 2),
            Shape::SecondBeforeFunction if args.len() == 4 => args.swap(2, 3),
            Shape::SortKey => match self.sort_key(args, table::is_typed_sort(row.canonical)) {
                SortReading::Plain => {}
                // `sort(xs, f, settings)` is `SORTBY(xs, settings, f)`: a
                // collection op, its function run once per member
                // (`Number.sort`'s is `SORTBY_NUMBER`).
                SortReading::ByFunction => {
                    if args.len() == 3 {
                        args.swap(1, 2);
                    }
                    **callee = canonical_callee(table::keyed_callee(row.canonical), callee_at);
                    return;
                }
                // A retired sort is refused as retired alone: its settings
                // are judged once it is renamed.
                SortReading::SettingsRefused { .. } if row.retired => {}
                SortReading::SettingsRefused { at } => {
                    let message = table::sort_settings_rule(row.current);
                    self.findings.push(Finding { code: SETTINGS_CODE, message, at, edits: None, unless_bound: None, safe: false, unsafe_if_bound: Vec::new() });
                }
            },
            Shape::AiTier if args.len() == 2 => {
                let tier = match &mut args[1].value {
                    MExpr::Map { entries, .. } if entries.len() == 1 => match &mut entries[0] {
                        MapMember::Entry { key: MapKey::Name(k), value } if k.text == "tier" => Some(take(value)),
                        _ => None,
                    },
                    _ => None,
                };
                // `ai` is removed, and the checker refuses the call: its
                // settings need no rule of their own.
                match tier {
                    Some(tier) => args[1].value = tier,
                    None => args.truncate(1),
                }
            }
            Shape::CallbackClosure => {
                let body = match args.first_mut().map(|a| &mut a.value) {
                    Some(MExpr::Closure { params, body, .. }) if params.is_empty() => match body.as_mut() {
                        ClosureBody::Expr { expr } => Some(take(expr)),
                        ClosureBody::Block { .. } => None,
                    },
                    _ => None,
                };
                match body {
                    Some(body) => args[0].value = body,
                    None => {
                        self.not_yet(at, "for now `callback` takes `() => f(x)`: no parameters, one call".into());
                        return;
                    }
                }
            }
            Shape::JsonStringify => {
                let end = At { start: at.end, end: at.end };
                args.push(CallArg { name: None, value: MExpr::String { quote: Quote::Double, parts: vec![StringPart::Text("JSON".into())], at: end } });
            }
            _ => {}
        }
        **callee = canonical_callee(row.canonical, callee_at);
    }

    /// `sort(xs)` and `sort(xs, { order: "desc" })` sort plain values by
    /// themselves, as `SORT(xs)` and `SORT(xs, DESC)` do, and so does the key
    /// `(x) => x`; any other key is a function (`SORTBY`), run per member
    /// with the member bound to its parameter — never a name read in the
    /// member's scope, where an outer variable would hide its field. A typed
    /// sort (`typed`) is a family function, whose order is the text `"desc"`
    /// (`NUMBER.SORT(xs, "desc")`).
    fn sort_key(&mut self, args: &mut Vec<CallArg>, typed: bool) -> SortReading {
        let is_settings = |e: &MExpr| matches!(e, MExpr::Map { .. });
        let keyed = match args.len() {
            0 | 1 => false,
            2 => !is_settings(&args[1].value),
            _ => true,
        };
        if keyed && !is_identity(&args[1].value) {
            return SortReading::ByFunction;
        }
        if args.len() > 3 {
            return SortReading::ByFunction;
        }
        let settings_last = args.len() > 1 && is_settings(&args[args.len() - 1].value);
        if keyed && args.len() == 3 && !settings_last {
            return SortReading::ByFunction;
        }
        let order = if settings_last {
            let settings = &args[args.len() - 1].value;
            let written = match settings {
                MExpr::Map { entries, .. } => match entries.as_slice() {
                    [MapMember::Entry { key: MapKey::Name(k), value: MExpr::String { parts, at, .. } }] if k.text == "order" => match parts.as_slice() {
                        [StringPart::Text(t)] if t == "asc" || t == "desc" => Some((t.to_ascii_uppercase(), *at)),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            };
            if written.is_none() {
                let at = settings.at();
                args.pop();
                if keyed {
                    args.remove(1);
                }
                return SortReading::SettingsRefused { at };
            }
            written
        } else {
            None
        };
        if let Some((direction, at)) = order {
            let last = args.len() - 1;
            args[last].value = if typed {
                MExpr::String { quote: Quote::Double, parts: vec![StringPart::Text(direction.to_ascii_lowercase())], at }
            } else {
                name_expr(&direction, at)
            };
        }
        if keyed {
            args.remove(1);
        }
        SortReading::Plain
    }
}

/// A call of the tree's `SORT` (the retired `sort`, in any form it is
/// read from), its arguments read as the typed sorts that replace it take
/// them (`Number.sort(xs, f, { order })`): the edits that write them so,
/// which the checker, knowing which typed sort it is, joins to the rename
/// of its callee; and the pieces a remedy writes the call from.
#[derive(Debug, Clone, PartialEq)]
pub struct SortArguments<'e> {
    pub list: &'e MExpr,
    /// The older field key (``SORT(rows, `score`)``), as the function that
    /// reads that field off each member.
    pub key: Option<FieldKey<'e>>,
    /// The order, as the settings record the typed sorts take (`{ order:
    /// "desc" }`), however it was written.
    pub settings: Option<String>,
    /// The edits, at offsets into the call's text, that write its arguments
    /// as the typed sorts take them (the older `DESC` as `{ order: "desc"
    /// }`, the field key as a function); none where they are written so.
    pub edits: Vec<Edit>,
}

/// The older field key of a sort: `field` read off each member through
/// `param` (`(r) => r.score`).
#[derive(Debug, Clone, PartialEq)]
pub struct FieldKey<'e> {
    pub field: &'e Name,
    pub param: &'static str,
    /// What the function answers (`r.score`, ``r.`Added At` ``).
    pub answers: String,
}

/// `SORT(…)`'s arguments, `args` as the tree holds them: an order last,
/// `ASC` or `DESC` (`/^(ASC|DESC)$/i`, as the lowering reads it), and a
/// bare name before it the older field key. `None` where they are no sort's
/// (`SORT(xs, 1)`).
pub fn sort_arguments<'e>(args: &'e [CallArg], src: &Utf16) -> Option<SortArguments<'e>> {
    let direction = |e: &MExpr| match e {
        MExpr::Name { name, .. } if name.text.eq_ignore_ascii_case("ASC") || name.text.eq_ignore_ascii_case("DESC") => Some(name.text.to_ascii_lowercase()),
        _ => None,
    };
    let values: Vec<&MExpr> = args.iter().map(|a| &a.value).collect();
    let (rest, order) = match values.split_last() {
        Some((last, rest)) if !rest.is_empty() && direction(last).is_some() => (rest, Some(*last)),
        _ => (values.as_slice(), None),
    };
    let mut edits = Vec::new();
    let (list, key) = match rest {
        [list] => (*list, None),
        [list, MExpr::Name { name, at, .. }] => {
            let key = FieldKey { field: name, param: "r", answers: format!("r.{}", field_source(&name.text)) };
            edits.push(Edit { at: *at, text: format!("({}) => {}", key.param, key.answers) });
            (*list, Some(key))
        }
        _ => return None,
    };
    let settings = order.and_then(|o| {
        let d = direction(o)?;
        let settings = format!("{{ order: \"{d}\" }}");
        // `sort(xs, { order: "desc" })` reads into the tree's `DESC` at
        // the text `"desc"`: only the older order is written as the word.
        if src.text(o.at().start, o.at().end).trim().eq_ignore_ascii_case(&d) {
            edits.push(Edit { at: o.at(), text: settings.clone() });
        }
        Some(settings)
    });
    Some(SortArguments { list, key, settings, edits })
}
