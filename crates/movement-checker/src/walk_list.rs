//! The walks each function makes from a connection, as the check answer lists
//! them (`walks`): a host that installs a program reads which lookups its
//! modules will be asked, as it reads a listen's plan, instead of scanning the
//! source for brackets. Each walk is the typing's own (`walk_steps`), noted
//! as it types it, wherever it is written: a statement's head, an
//! expression, a call's argument, `exists(…)`, a hop's WHERE, a closure.
//! Text in a string is never a walk; nothing walks the program again.
//!
//! A hop is written as a listen's plan writes one (`PlanHop`): its edge, the
//! record type it leaves (empty off the connection) and lands on, its alias,
//! and its WHERE whole. The engine hands that WHERE to the module only when
//! it is pure (`isPurePredicate`: it calls no function and walks no edge),
//! and checks it on what comes back otherwise.

use serde::Serialize;

use movement_parser::ast::{Program, Span, Statement};
use movement_parser::lowering::expression::{EdgeDirection, Expression, TraversalStep};

use crate::types::position::Position;

/// One walk from a connection, in the function it is written in.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionWalk {
    /// The function, by its name in the program.
    pub movement: String,
    /// The connection the walk starts from, by its name in the program.
    pub connection: String,
    /// That connection's module.
    pub adapter: String,
    /// Outermost first, up to the walk's last edge (a step past the module's
    /// graph, such as an extraction, ends the list).
    pub hops: Vec<WalkHop>,
    /// It is a wait (`await x-[:E]->`): it is answered by what arrives on its
    /// last edge, and its WHERE is judged by the host, never sent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub awaited: bool,
    /// The expression or the statement's head the walk is written in.
    pub span: Span,
}

/// One hop of a walk.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WalkHop {
    pub edge: String,
    /// Absent for an outgoing hop, as every listen's is.
    #[serde(skip_serializing_if = "is_outgoing")]
    pub direction: EdgeDirection,
    /// The record type the hop leaves: empty off the connection (one of its
    /// root collections); absent where the walk stands on several record
    /// types at once (on through a union's members).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The record type, or the union, it lands on; absent where it lands on
    /// several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<Expression>,
}

fn is_outgoing(direction: &EdgeDirection) -> bool {
    *direction == EdgeDirection::Outgoing
}

/// A walk from a connection as a typing noted it, before the check knows
/// which function holds it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NotedWalk {
    connection: String,
    adapter: String,
    awaited: bool,
    hops: Vec<WalkHop>,
}

/// The walk of `steps` off `start` as it is noted, given where each step
/// landed (`landings`, one per step); `None` for a walk that is not off a
/// connection.
pub(crate) fn noted(start: Option<&Position>, steps: &[TraversalStep], landings: &[Option<Position>], awaited: bool) -> Option<NotedWalk> {
    let Some(Position::Meta { instance }) = start else { return None };
    let mut from = Some(String::new());
    let mut hops = Vec::new();
    for (step, landing) in steps.iter().zip(landings) {
        let TraversalStep::Edge(step) = step else { break };
        let to = landing.as_ref().and_then(crate::story::landing_of).and_then(|(_, record_type)| record_type);
        hops.push(WalkHop {
            edge: step.edge_type_id.clone(),
            direction: step.direction,
            from: from.take(),
            to: to.clone(),
            alias: step.alias.clone(),
            filter: step.expression_filter.as_deref().cloned(),
        });
        from = to;
    }
    if hops.is_empty() {
        return None;
    }
    Some(NotedWalk { connection: instance.name.clone(), adapter: instance.adapter.clone().unwrap_or_else(|| instance.name.clone()), awaited, hops })
}

/// Each noted walk (by the span of the slot or head it was typed in), in the
/// function it is written in, in the order the check typed them, each once
/// per place. A walk no function holds (a listen's own) is left out: a
/// listen's plan says what it walks.
pub(crate) fn function_walks(program: &Program, noted: &[(Span, NotedWalk)]) -> Vec<FunctionWalk> {
    let movements: Vec<(&str, Span)> = program
        .statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Movement(movement) => Some((movement.name.as_str(), movement.span)),
            _ => None,
        })
        .collect();
    let mut walks: Vec<FunctionWalk> = Vec::new();
    for (span, walk) in noted {
        let Some((movement, _)) = movements.iter().find(|(_, at)| crate::story::contains(at, span)) else { continue };
        let listed = FunctionWalk {
            movement: movement.to_string(),
            connection: walk.connection.clone(),
            adapter: walk.adapter.clone(),
            hops: walk.hops.clone(),
            awaited: walk.awaited,
            span: *span,
        };
        if !walks.contains(&listed) {
            walks.push(listed);
        }
    }
    walks
}
