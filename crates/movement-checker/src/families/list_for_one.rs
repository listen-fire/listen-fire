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
use movement_parser::surface::table::spell;
use movement_parser::tree::MExpr;
use movement_parser::util::utf16::Utf16;

use crate::diagnostic::Diagnostic;
use crate::types::field::{Ty, collection_element_of, may_be_list, strip_absent};

/// What the refusal says after the place's own words: the value is a list,
/// and how to take one value from it; joined into text where the place
/// takes text (`joins`).
pub fn remedy(joins: bool) -> String {
    let (only, first) = (spell("ONLY"), spell("FIRST"));
    let join = if joins { format!(", or join them into one text with `{}`", spell("JOIN")) } else { String::new() };
    format!("a list is not one value: read one of its members, with `{only}(…)` where it holds one (the run fails where it holds more) or `{first}(…)` once it is in order{join}")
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

const APPLIES: &str = "; where it holds one record, read the field off that one — `{read}`, so `listen-fire upgrade --all` applies it";

/// The fix of each diagnostic raised in `slot` marked by `mark`: where the
/// marked value is a field read off a walk written in place, that read off
/// the walk's one record. A read written more than once is placed only
/// where every occurrence was refused, as the diagnostics do not say which
/// occurrence they are about (`value_itself::place_fixes`'s rule).
pub fn place_fixes(slot: &ExprSlot, diagnostics: &mut [Diagnostic]) {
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
