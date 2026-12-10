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

use crate::run::Failure;

/// How many records a walk holds off the one record it starts at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WalkHolds {
    Many,
    OneOrZero,
    One,
}

/// What `step`'s edge declares it holds off a record of type `from`, and
/// the type it lands on; `None` where it holds any number.
fn declared(schema: Option<&InstanceSchema>, from: Option<&str>, step: &EdgeStep) -> Option<(EdgeHolds, String)> {
    let schema = schema?;
    if step.direction != EdgeDirection::Outgoing {
        return None;
    }
    let edge = schema.positions.get(from?)?.edges.get(&step.edge_type_id)?;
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
        at = Some(target);
    }
    holds
}

/// A hop's fetch off one record of type `from` answered `answered` records
/// (before the hop's WHERE): more than one on an edge that holds one, or
/// none on one that holds exactly one and whose hop neither filters nor
/// limits, fails the run. A pushed LIMIT the module honours may hide a
/// record past it: the author asked for no more.
pub(crate) fn enforce(schema: Option<&InstanceSchema>, from: Option<&str>, step: &EdgeStep, answered: usize) -> Result<(), Failure> {
    let Some((declared, _)) = declared(schema, from, step) else { return Ok(()) };
    let narrowed = step.expression_filter.is_some() || step.cardinality.as_ref().is_some_and(|c| c.limit.is_some());
    let wrong = answered > 1 || (answered == 0 && declared == EdgeHolds::One && !narrowed);
    if !wrong {
        return Ok(());
    }
    let from = from.unwrap_or_default();
    let holds = match declared {
        EdgeHolds::One => "exactly one record",
        EdgeHolds::OneOrZero => "one record or none",
    };
    Err(Failure::engine(
        "MOVENG_RUNTIME",
        format!(
            "'{from}-[:{edge}]->' answered {answered} records for one {from}, and the module declares the edge holds {holds}. The module's declaration or its data is wrong: a walk over this edge cannot be read as many.",
            edge = step.edge_type_id
        ),
    ))
}
