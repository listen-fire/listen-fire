//! A listen's name, which everything kept for it is filed under (its
//! receipts, its pause, its resolution, the arrivals it holds, its place in a
//! poll): a digest of its walk as the author wrote it, each type by the name
//! it shows, exactly as 0.18.1 made it.
//!
//! Program text names a type only by the name it shows. If a module changes
//! a type's id (to give its tables stable ids), the program does not change,
//! and neither does the listen's name, so nothing kept is moved. If a vendor
//! renames a table, the program stops checking and the author edits the
//! walk, which is a new listen in any case.
//!
//! Where two types of one connection show one name, the walk as written
//! cannot say which of them a hop means, and the name carries that type's
//! key. On 0.18.1 two such listens shared one name, so there is no state of
//! theirs to keep.

use std::cmp::Ordering;

use movement_checker::types::position::shown_name;
use movement_parser::catalog::helpers::union_key;
use movement_parser::catalog::types::InstanceSchema;
use movement_parser::listen_plan::PlanHop;
use movement_parser::util::js::cmp_utf16;

use crate::routing::Listen;

/// The name `listen` is known by: its plan with each type written as the
/// author writes it (a narrowed member by its type's name and the member's
/// label, a union by the names its members show), and a union's members in
/// the order those names sort in, as 0.18.1 listed them.
pub fn of(listen: &Listen) -> String {
    let Some(schema) = listen.schema.as_ref() else { return listen.named_by(&listen.plan) };
    let mut plan = listen.plan.clone();
    for hop in plan.hops.iter_mut().chain(plan.members.iter_mut().flat_map(|member| member.hops.iter_mut())) {
        written(schema, hop);
    }
    plan.members.sort_by(|a, b| a.hops.iter().zip(&b.hops).map(|(x, y)| cmp_utf16(&x.to, &y.to)).find(|order| order.is_ne()).unwrap_or(Ordering::Equal));
    listen.named_by(&plan)
}

fn written(schema: &InstanceSchema, hop: &mut PlanHop) {
    hop.from = type_written(schema, &hop.from);
    hop.to = type_written(schema, &hop.to);
    hop.member_of = hop.member_of.as_deref().map(|union| type_written(schema, union));
}

fn type_written(schema: &InstanceSchema, key: &str) -> String {
    if let Some(members) = schema.unions.as_ref().and_then(|unions| unions.get(key)) {
        return union_key(&members.iter().map(|member| type_written(schema, member)).collect::<Vec<_>>());
    }
    let shown = shown_name(schema, key);
    let showing = schema.positions.keys().filter(|other| shown_name(schema, other) == shown).count();
    if showing > 1 { key.to_string() } else { shown.to_string() }
}
