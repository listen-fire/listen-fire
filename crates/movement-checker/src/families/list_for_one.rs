//! A list where one value is taken: a field that holds one value, a
//! comparison with one value. Each place refuses it by its own rule
//! (MOV_WRITE_FIELD_TYPE, MOV_COMPARE_TYPE_MISMATCH), by the value's type
//! (`field::may_be_list`), whatever wrote it: a field read off a walk over
//! an edge that holds many, `Text.split`, a `coalesce` or a condition with
//! a list on one side. This says the remedy those rules print, and places
//! the one fix: a field read off a walk written in place is read off the one
//! record it holds (`only(walk)?.Field`, the text part's assembly,
//! `typed_spelling::read_off_its_one_record`), where the read fits the
//! place. Only the fix looks at how the value was written.

use movement_parser::ast::ExprSlot;
use movement_parser::lowering::expression::Expression;
use movement_parser::surface::table::{MemberType, as_text, spell};
use movement_parser::tree::MExpr;
use movement_parser::util::utf16::Utf16;

use crate::diagnostic::Diagnostic;
use crate::types::field::{Ty, collection_element_of, may_be_list, strip_absent};

/// How a list is joined into one text where the place takes text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// The place takes no text, or a join of this list is not a form that
    /// checks clean (a list of lists, members of no one type).
    No,
    /// `Text.join(xs, …)`: the members are text. `unordered`: the list is
    /// one in no order (a walk read over many), which `Text.join` refuses.
    Direct { unordered: bool },
    /// `Text.join` refuses members that are not text: each member of type
    /// `of` is written as text first, as the release's one table of text
    /// conversions writes it (`table::as_text`).
    Mapped { of: MemberType, unordered: bool },
}

/// How `list` is joined into text, where the place `takes_text`: by the
/// rule `Text.join` holds its list to (`members::members_written_as_text`),
/// so what a message names checks clean.
pub fn join_of(takes_text: bool, list: &Ty) -> Join {
    use crate::families::members::{MemberKind, member_of, members_written_as_text};
    if !takes_text {
        return Join::No;
    }
    let Some(members) = collection_element_of(list).map(|member| member_of(&member)) else { return Join::No };
    let unordered = matches!(strip_absent(list), Ty::List { unordered: true, .. });
    match members.kind {
        MemberKind::Of(of) if of != MemberType::Text => Join::Mapped { of, unordered },
        _ if members_written_as_text(&members) => Join::No,
        _ => Join::Direct { unordered },
    }
}

/// The clause that joins a list into one text, led by its comma; empty
/// where there is no join to name.
fn join_clause(join: Join) -> String {
    let joined = spell("JOIN");
    let once = |unordered: bool| if unordered { " once it is in order" } else { "" };
    match join {
        Join::No => String::new(),
        Join::Direct { unordered } => format!(", or join them into one text with `{joined}`{}", once(unordered)),
        Join::Mapped { of, unordered } => {
            let written = as_text(of).now.over("x");
            format!(", or join them into one text with each member written as text first, `{joined}(map(…, (x) => {written}), …)`{}", once(unordered))
        }
    }
}

/// What the refusal says after the place's own words: the value is a list,
/// and how to take one value from it; joined into text where the place
/// takes text (`join`).
pub fn remedy(join: Join) -> String {
    let (only, first) = (spell("ONLY"), spell("FIRST"));
    format!("a list is not one value: read one of its members, with `{only}(…)` where it holds one (the run fails where it holds more) or `{first}(…)` once it is in order{}", join_clause(join))
}

/// What a refusal says after the place's own words where a list is compared
/// with a value of its member type: the membership test first (`form`, as
/// the program's own operands print it, `generic_membership` where they
/// cannot be printed), then the way to read one member.
pub fn membership_remedy(form: &str, join: Join) -> String {
    let (only, first) = (spell("ONLY"), spell("FIRST"));
    format!("a list is not one value: ask whether it holds the value with `{form}`, or read one of its members, with `{only}(…)` where it holds one (the run fails where it holds more) or `{first}(…)` once it is in order{}", join_clause(join))
}

/// The membership test with its operands left as `…`, for a message whose
/// operands cannot be printed (`membership_form`).
pub fn generic_membership(in_walk: bool, negated: bool) -> String {
    membership_form(in_walk, negated, "…", "…")
}

/// `list` holds `one`, as a program writes it: `List.includes(xs, v)`
/// inside a walk's brackets and outside them; its negation `NOT …` inside
/// them, `!…` outside.
pub fn membership_form(in_walk: bool, negated: bool, list: &str, one: &str) -> String {
    let test = format!("{}({list}, {one})", list_includes());
    match (in_walk, negated) {
        (_, false) => test,
        (true, true) => format!("NOT {test}"),
        (false, true) => format!("!{test}"),
    }
}

/// The call that asks whether a list holds a value, as this release spells it.
fn list_includes() -> &'static str {
    use movement_parser::surface::table::{SPELLINGS, Shape};
    SPELLINGS.iter().find(|row| row.shape == Shape::ListIncludes && !row.old_only).map_or("List.includes", |row| row.current)
}

/// The one member of a list read where `fits` takes it: the list's member,
/// where the list is no union and its member is no list. What
/// `only(walk)?.Field` reads, absence aside.
pub fn member_read(list: &Ty, fits: &dyn Fn(&Ty) -> bool) -> bool {
    matches!(strip_absent(list), Ty::List { .. } | Ty::Tuple { .. })
        && collection_element_of(list).is_some_and(|member| !may_be_list(&member) && fits(strip_absent(&member)))
}

/// Marks `diagnostic` for the fix its slot places (`place_fixes`): `list`
/// is the refused value as lowered.
pub fn mark(diagnostic: &mut Diagnostic, list: &Expression) {
    diagnostic.list_read = Some(list.clone());
}

/// Drops the comparison refusals that only follow from a walk with no root
/// (`-[:Owner]->.Title == "a"`) where that walk was refused for it
/// (MOV_WALK_ROOTLESS, among `reported`): the fault is said once, and the
/// membership test the comparison would offer is rootless too. A comparison
/// is the one written in `slot` that lowers to the refusal's own, and it
/// follows only where a refusal starts at the rootless walk it is made of.
/// Where that walk was not refused, or the comparison is written more than
/// once and not every one was, the comparison's refusal stands.
pub fn drop_rootless_followers(diagnostics: &mut Vec<Diagnostic>, reported: &[Diagnostic], slot: &ExprSlot) {
    use crate::families::calls::{expression_children, span_of_extent};
    if !diagnostics.iter().any(|d| d.code == crate::codes::COMPARE_TYPE_MISMATCH && d.list_compared.is_some()) {
        return;
    }
    let Ok(tree) = movement_parser::expr::parse_expression(&slot.raw) else { return };
    let refused: Vec<_> = reported.iter().filter(|d| d.code == crate::codes::WALK_ROOTLESS).map(|d| d.span.start).collect();
    fn rootless_walk(e: &MExpr) -> Option<movement_parser::tree::At> {
        match e {
            MExpr::Path { root: None, hops, at } if !hops.is_empty() => Some(*at),
            _ => expression_children(e).into_iter().find_map(rootless_walk),
        }
    }
    fn comparisons<'t>(e: &'t MExpr, into: &mut Vec<&'t MExpr>) {
        if matches!(e, MExpr::Binary { .. }) {
            into.push(e);
        }
        for child in expression_children(e) {
            comparisons(child, into);
        }
    }
    // A field read inside a hop's WHERE lowers to the edge's own property
    // where the comparison was typed in context: the same read.
    fn plain(e: &Expression) -> serde_json::Value {
        fn read_as_property(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(map) => {
                    if map.get("type").is_some_and(|t| t == "edge_property") {
                        map.insert("type".into(), "property".into());
                    }
                    map.values_mut().for_each(read_as_property);
                }
                serde_json::Value::Array(items) => items.iter_mut().for_each(read_as_property),
                _ => {}
            }
        }
        let mut value = crate::families::value_itself::plain(e);
        read_as_property(&mut value);
        value
    }
    let mut all = Vec::new();
    comparisons(&tree, &mut all);
    diagnostics.retain(|d| {
        let Some(compared) = d.list_compared.as_ref().filter(|_| d.code == crate::codes::COMPARE_TYPE_MISMATCH) else { return true };
        let whole = plain(&compared.whole);
        let written: Vec<&&MExpr> = all.iter().filter(|e| movement_parser::lowering::lower_expression(e, &slot.raw).is_ok_and(|lowered| plain(&lowered) == whole)).collect();
        let follows = |e: &MExpr| {
            let MExpr::Binary { left, right, .. } = e else { return false };
            [left, right].into_iter().filter_map(|operand| rootless_walk(operand)).any(|walk| refused.contains(&span_of_extent(slot, walk).start))
        };
        written.is_empty() || !written.iter().all(|e| follows(e))
    });
}

/// Marks `diagnostic` for the membership fix its slot places.
pub fn mark_compared(diagnostic: &mut Diagnostic, compared: crate::diagnostic::ListCompared) {
    diagnostic.list_compared = Some(compared);
}

const APPLIES: &str = "; where it holds one record, read the field off that one — `{read}`, so `listen-fire upgrade --all` applies it";

/// The fix of each diagnostic raised in `slot` marked by `mark`: where the
/// marked value is a field read off a walk written in place, that read off
/// the walk's one record. A read written more than once is placed only
/// where every occurrence was refused, as the diagnostics do not say which
/// occurrence they are about (`value_itself::place_fixes`'s rule).
pub fn place_fixes(slot: &ExprSlot, diagnostics: &mut [Diagnostic]) {
    place_membership(slot, diagnostics);
    if !diagnostics.iter().any(|d| d.list_read.is_some()) {
        return;
    }
    let marks: Vec<Option<serde_json::Value>> = diagnostics.iter_mut().map(|d| d.list_read.take().map(|m| crate::families::value_itself::plain(&m))).collect();
    let Ok(tree) = movement_parser::expr::parse_expression(&slot.raw) else { return };
    let src = Utf16::new(&slot.raw);
    let mut reads = Vec::new();
    walk_reads(&tree, &mut reads);
    let lowered: Vec<Option<serde_json::Value>> =
        reads.iter().map(|read| movement_parser::lowering::lower_expression(read, &slot.raw).ok().map(|e| crate::families::value_itself::plain(&e))).collect();
    let mut taken = vec![false; reads.len()];
    for (diagnostic, mark) in diagnostics.iter_mut().zip(&marks) {
        let Some(mark) = mark else { continue };
        let same = |i: usize| lowered[i].as_ref() == Some(mark);
        if (0..reads.len()).filter(|&i| same(i)).count() != marks.iter().flatten().filter(|m| *m == mark).count() {
            continue;
        }
        let Some(i) = (0..reads.len()).find(|&i| !taken[i] && same(i)) else { continue };
        taken[i] = true;
        let MExpr::Member { object, .. } = reads[i] else { continue };
        let field = src.text(object.at().end, reads[i].at().end);
        let Some((read, fix)) = crate::families::typed_spelling::read_off_its_one_record(object, ")?", &field, &src) else { continue };
        let edits: Vec<serde_json::Value> = std::iter::once((fix.at, fix.text.as_str()))
            .chain(fix.also.iter().map(|also| (also.at, also.text.as_str())))
            .map(|(at, text)| serde_json::json!({ "span": crate::families::calls::span_of_extent(slot, at), "text": text }))
            .collect();
        diagnostic.fix = Some(serde_json::json!({ "edits": edits }));
        diagnostic.message.push_str(&APPLIES.replace("{read}", &read));
    }
}

/// Each field read off a walk written in place (`m-[:Lair]->.Title`), never
/// through `?.`, in the order written.
fn walk_reads<'t>(e: &'t MExpr, into: &mut Vec<&'t MExpr>) {
    if let MExpr::Member { object, optional: false, .. } = e
        && matches!(object.as_ref(), MExpr::Path { .. })
    {
        into.push(e);
    }
    for child in crate::families::calls::expression_children(e) {
        walk_reads(child, into);
    }
}

/// The fix of each diagnostic marked by `mark_compared`: the comparison as
/// written, replaced by the membership test over its two operands' own text
/// (never edited), and the message's generic form printed over them. Placed
/// only where both operands are on one line, and where the comparison is
/// written once or every occurrence was refused (the diagnostics do not say
/// which occurrence they are about). A test that is an operand of another
/// operator is parenthesised.
fn place_membership(slot: &ExprSlot, diagnostics: &mut [Diagnostic]) {
    if !diagnostics.iter().any(|d| d.list_compared.is_some()) {
        return;
    }
    let marks: Vec<Option<crate::diagnostic::ListCompared>> = diagnostics.iter_mut().map(|d| d.list_compared.take()).collect();
    let plain = |e: &Expression| crate::families::value_itself::plain(e);
    let Ok(tree) = movement_parser::expr::parse_expression(&slot.raw) else { return };
    let src = Utf16::new(&slot.raw);
    let mut found = Vec::new();
    comparisons(&tree, None, &mut found);
    let lowered: Vec<Option<serde_json::Value>> =
        found.iter().map(|(node, _)| movement_parser::lowering::lower_expression(node, &slot.raw).ok().map(|e| plain(&e))).collect();
    let mut taken = vec![false; found.len()];
    for (diagnostic, mark) in diagnostics.iter_mut().zip(&marks) {
        let Some(mark) = mark else { continue };
        let whole = plain(&mark.whole);
        let same = |i: usize| lowered[i].as_ref() == Some(&whole);
        if (0..found.len()).filter(|&i| same(i)).count() != marks.iter().flatten().filter(|m| plain(&m.whole) == whole).count() {
            continue;
        }
        let Some(i) = (0..found.len()).find(|&i| !taken[i] && same(i)) else { continue };
        taken[i] = true;
        let (node, wrap) = found[i];
        let MExpr::Binary { left, right, at, .. } = node else { continue };
        if src.text(at.start, at.end).contains(['\n', '\r']) {
            continue;
        }
        let (list, one) = if mark.list_on_right { (right, left) } else { (left, right) };
        let (Some(list), Some(one)) = (printable(list, &src), printable(one, &src)) else { continue };
        let form = membership_form(mark.in_walk, mark.negated, &list, &one);
        let generic = generic_membership(mark.in_walk, mark.negated);
        diagnostic.message = diagnostic.message.replacen(&format!("`{generic}`"), &format!("`{form}`"), 1);
        let text = if wrap { format!("({form})") } else { form };
        diagnostic.fix = Some(serde_json::json!({ "edits": [{ "span": crate::families::calls::span_of_extent(slot, *at), "text": text }] }));
        diagnostic.message.push_str(MEMBERSHIP_APPLIES);
    }
}

const MEMBERSHIP_APPLIES: &str = "; `listen-fire upgrade --all` applies it, and that test reads the list's members, which a comparison with one value does not";

/// An operand as written, where it can be copied into a message and a fix:
/// on one line, and not a nested call whose place holds its name.
fn printable(operand: &MExpr, src: &Utf16) -> Option<String> {
    let at = operand.at();
    let text = src.text(at.start, at.end);
    (!text.contains(['\n', '\r']) && crate::families::typed_spelling::quotable_operand(operand, src).is_some()).then_some(text)
}

/// Each `==` and `!=` written in `e`, and whether a test written in its
/// place needs parentheses: where an operator or a read takes it as an
/// operand.
fn comparisons<'t>(e: &'t MExpr, parent: Option<&MExpr>, into: &mut Vec<(&'t MExpr, bool)>) {
    use movement_parser::tree::BinaryOp;
    if matches!(e, MExpr::Binary { op: BinaryOp::Eq | BinaryOp::Ne, .. }) {
        let operand = match parent {
            Some(MExpr::Binary { op, .. }) => !matches!(op, BinaryOp::And | BinaryOp::Or),
            Some(MExpr::Unary { .. } | MExpr::Member { .. } | MExpr::Index { .. } | MExpr::Within { .. } | MExpr::Is { .. }) => true,
            _ => false,
        };
        into.push((e, operand));
    }
    for child in crate::families::calls::expression_children(e) {
        comparisons(child, Some(e), into);
    }
}
