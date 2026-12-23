//! How many records an edge holds off one record, as its module declares
//! it (the catalog's `holds`: exactly one, one or none, absent for any
//! number), as a run reads it: the checker types a walk by it, so a walk
//! read holds what that type says, and a hop whose module answers a number
//! the edge does not hold fails the run.
//!
//! An edge is counted forward, off a record of the type that declares it,
//! when it lands on one type: a backwards hop, an edge that lands on one of
//! several types and a hop off a type the catalog does not describe hold
//! any number (as the checker reads them).

use movement_parser::catalog::types::{EdgeHolds, InstanceSchema};
use movement_parser::lowering::expression::{EdgeDirection, EdgeStep, TraversalStep};

use crate::bindings::Landed;
use crate::js::Js;
use crate::run::Failure;
use crate::traverse::{Read, record_id};

/// How many records a walk holds off the one record it starts at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WalkHolds {
    Many,
    OneOrZero,
    One,
}

/// What `step`'s edge declares it holds off a record of type `from`, and
/// the type it lands on; `None` where it holds any number (and `enforce`
/// holds a hop to nothing).
pub(crate) fn declared(schema: Option<&InstanceSchema>, from: Option<&str>, step: &EdgeStep) -> Option<(EdgeHolds, String)> {
    let schema = schema?;
    if step.direction != EdgeDirection::Outgoing {
        return None;
    }
    let from = from?;
    let position = schema.positions.get(from)?;
    // `-[:@old]->` is the engine's own edge, and it holds the record as it
    // stood before the write, or none where the write created it.
    if crate::reading::is_old_edge(step) {
        return Some((EdgeHolds::OneOrZero, from.to_string()));
    }
    let edge = position.edges.get(&step.edge_type_id)?;
    let one_landing = edge.polymorphic != Some(true) && !schema.unions.as_ref().is_some_and(|unions| unions.contains_key(&edge.target));
    Some((edge.holds.filter(|_| one_landing)?, edge.target.clone()))
}

/// How many records `steps` hold off one record of type `from`: many if a
/// hop holds many; else one or none if a hop may hold none (it says so, or
/// a WHERE or a LIMIT in the brackets of an edge that holds exactly one
/// may leave none); else exactly one.
pub(crate) fn walk_holds(schema: Option<&InstanceSchema>, from: Option<&str>, steps: &[TraversalStep]) -> WalkHolds {
    let mut at = from.map(str::to_string);
    let mut holds = WalkHolds::One;
    for step in steps {
        let TraversalStep::Edge(step) = step else { return WalkHolds::Many };
        let Some((declared, target)) = declared(schema, at.as_deref(), step) else { return WalkHolds::Many };
        let narrowed = step.expression_filter.is_some() || step.cardinality.as_ref().is_some_and(|c| c.limit.is_some());
        if declared == EdgeHolds::OneOrZero || narrowed {
            holds = WalkHolds::OneOrZero;
        }
        at = Some(match schema {
            Some(schema) => selected_member(schema, target, step),
            None => target,
        });
    }
    holds
}

/// The type one hop `step` lands on off a record of type `from`, as the
/// catalog declares its edge (off the connection itself, `meta`, its
/// collection's target, as the checker types a walk off a connection),
/// narrowed to the member its WHERE selects (`selected_member`): what every
/// record the hop reaches is read as. `None` where the hop lands on several
/// types, is backwards, or is not described (its records are read by their
/// stamps).
pub(crate) fn landing_of(schema: Option<&InstanceSchema>, from: Option<&str>, step: &EdgeStep) -> Option<String> {
    let schema = schema?;
    if step.direction != EdgeDirection::Outgoing {
        return None;
    }
    let (target, polymorphic) = match from? {
        // A collection whose type has no position (one known only by what
        // is written to it) declares nothing to read its records by.
        "meta" => (schema.collections.get(&step.edge_type_id).map(|c| &c.target).filter(|target| schema.positions.contains_key(*target))?, false),
        from => {
            let edge = schema.positions.get(from)?.edges.get(&step.edge_type_id)?;
            (&edge.target, edge.polymorphic == Some(true))
        }
    };
    if polymorphic || schema.unions.as_ref().is_some_and(|unions| unions.contains_key(target)) {
        return None;
    }
    Some(selected_member(schema, target.clone(), step))
}

/// The member of `target` a hop's WHERE selects, as the checker types the
/// hop (movement-checker infer.rs `selected_member`): the host's narrowing
/// when it registered one, else the member the WHERE pins by a literal;
/// `target` itself where it selects none. Its records are that member's, so
/// a later hop off one reads the member's edges and their counts, and a
/// field the member alone declares.
fn selected_member(schema: &InstanceSchema, target: String, step: &EdgeStep) -> String {
    let Some(filter) = step.expression_filter.as_deref() else { return target };
    let key = movement_parser::catalog::helpers::refinement_key(&target, &serde_json::to_value(filter).expect("an expression is JSON"));
    let refined = schema.refinements.as_ref().and_then(|refinements| refinements.get(&key)).filter(|refined| schema.positions.contains_key(*refined)).cloned();
    refined.or_else(|| movement_checker::types::pinned_member::pinned_member(schema, &target, filter)).unwrap_or(target)
}

/// A hop's fetch off `start` answered `answered` records (before the hop's
/// WHERE): more than one on an edge that holds one, or none on one that
/// holds exactly one and whose hop neither filters nor limits, fails the
/// run. The edge is the one declared on the type `start` is read as (its
/// landing type where a walk reached it, as the checker types it; else its
/// stamp). A pushed LIMIT the module honours may hide a record past it: the
/// author asked for no more.
pub(crate) fn enforce(start: &Landed, step: &EdgeStep, answered: usize) -> Result<(), Failure> {
    let read = &start.read;
    let from = start.read_as();
    let Some((declared, _)) = declared(read.graph.schema.as_ref(), from.as_deref(), step) else { return Ok(()) };
    let narrowed = step.expression_filter.is_some() || step.cardinality.as_ref().is_some_and(|c| c.limit.is_some());
    let none = answered == 0 && declared == EdgeHolds::One && !narrowed;
    if answered <= 1 && !none {
        return Ok(());
    }
    let from = from.unwrap_or_default();
    let walk = format!("'{from}-[:{edge}]->'", edge = step.edge_type_id);
    let off = off_the_record(&from, &start.position(), read);
    let message = if none {
        format!("{walk} answered no record {off}, and the module declares the edge holds exactly one record. The module declares the edge is never empty, so its declaration or its data is wrong.")
    } else {
        let holds = match declared {
            EdgeHolds::One => "exactly one record",
            EdgeHolds::OneOrZero => "one record or none",
        };
        format!("{walk} answered {answered} records {off}, and the module declares the edge holds {holds}. The module's declaration or its data is wrong: a walk over this edge cannot be read as many.")
    };
    Err(Failure::engine("MOVENG_RUNTIME", message))
}

/// A walk read as one record (every hop's edge holds one, off the type
/// `start` is read as, as the catalog names each landing) reached `reached`
/// records off `start`: two or more, or none where every edge holds exactly
/// one. A hop's own check did not see it, and the walk cannot be read as its
/// type says.
pub(crate) fn reached(start: &Landed, steps: &[TraversalStep], reached: usize) -> Failure {
    let read = &start.read;
    let from = start.read_as().unwrap_or_default();
    let hops: String = steps
        .iter()
        .map(|step| match step {
            TraversalStep::Edge(step) => format!("-[:{}]->", step.edge_type_id),
            _ => "-[…]->".to_string(),
        })
        .collect();
    let off = off_the_record(&from, &start.position(), read);
    let message = if reached == 0 {
        format!("'{from}{hops}' reached no record {off}, and the module declares each edge along it holds exactly one record. The module declares those edges are never empty, so its declaration or its data is wrong.")
    } else {
        format!("'{from}{hops}' reached {reached} records {off}, and the module declares each edge along it holds at most one record. The module's declaration or its data is wrong: a walk read as one record cannot hold many.")
    };
    Failure::engine("MOVENG_RUNTIME", message)
}

/// Where a walk started, for a message: the record's type and id, in the
/// module as the program connected it (`connect world`); a record with no
/// stable id is named by its type alone.
fn off_the_record(from: &str, start: &Js, read: &Read) -> String {
    let module = &read.graph.adapter_slug;
    match record_id(start) {
        Js::String(id) => format!("for the {from} '{id}' in module '{module}'"),
        _ => format!("for one {from} in module '{module}'"),
    }
}

#[cfg(test)]
mod tests {
    use movement_parser::lowering::expression::TraversalStep;

    /// What a hop pushes to its module for a WHERE that tests a field holding
    /// many options against one option: `==` (which the checker now refuses
    /// for a list), membership and its negation. Membership reaches the
    /// module in one form however it is spelled (`List.includes(c.F, v)`,
    /// the retired `v IN c.F` and `c.F CONTAINS v`): op `contains`, the field
    /// on the left. The engine translates none of them further.
    #[test]
    fn what_a_hop_pushes_for_a_list_field_compared_and_tested_for_membership() {
        let pushed = |hops: &str| {
            let crate::traverse::Probe::Walk(steps) = crate::traverse::head_probe("crm", hops, &[]).unwrap_or_else(|_| panic!("{hops}")) else { panic!("{hops}") };
            let [TraversalStep::Edge(step)] = steps.as_slice() else { panic!("{hops}") };
            let members = crate::order_limit::hop_pushdown(step).members(&[]);
            members.into_iter().map(|(k, v)| format!("{k}: {}", crate::js::json_stringify(&v, 0))).collect::<Vec<_>>()
        };
        assert_eq!(pushed("-[c:companies WHERE c.Categories == \"Lead\"]->"), vec![r#"where: {"type":"compare","op":"eq","left":{"type":"edge_property","propertyTypeId":"Categories","fieldOnly":true},"right":{"type":"static","value":"Lead"}}"#]);
        let held = r#"where: {"type":"compare","op":"contains","left":{"type":"edge_property","propertyTypeId":"Categories","fieldOnly":true},"right":{"type":"static","value":"Lead"}}"#;
        for spelled in ["List.includes(c.Categories, \"Lead\")", "\"Lead\" IN c.Categories", "c.Categories CONTAINS \"Lead\""] {
            assert_eq!(pushed(&format!("-[c:companies WHERE {spelled}]->")), vec![held], "{spelled}");
        }
        let not_held = r#"where: {"type":"not","expression":{"type":"compare","op":"contains","left":{"type":"edge_property","propertyTypeId":"Categories","fieldOnly":true},"right":{"type":"static","value":"Lead"}}}"#;
        for spelled in ["NOT List.includes(c.Categories, \"Lead\")", "NOT (\"Lead\" IN c.Categories)"] {
            assert_eq!(pushed(&format!("-[c:companies WHERE {spelled}]->")), vec![not_held], "{spelled}");
        }
    }
}
