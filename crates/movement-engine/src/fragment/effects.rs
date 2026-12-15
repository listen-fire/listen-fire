//! What a piece may do, read off the story analysis of its generated program.

use std::collections::HashMap;

use movement_parser::ast::{Loc, Program, Span, Statement};
use serde_json::Value as Json;

use super::FragmentEffects;
use super::wrapper::WRAPPER;

fn names(row: &Json, key: &str) -> Vec<String> {
    row[key].as_array().map(|names| names.iter().filter_map(|name| name.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn span_of(node: &Json) -> Option<Span> {
    serde_json::from_value(node["span"].clone()).ok()
}

fn inside(span: Span, outer: Span) -> bool {
    let key = |at: Loc| (at.line, at.col);
    key(outer.start) <= key(span.start) && key(span.end) <= key(outer.end)
}

/// The wrapper's effect row. A fire adds nothing to a row (a fired run is
/// its own), so `fires` is read from the fires themselves: one in the
/// wrapper or in any function it reaches through calls.
pub(crate) fn of(story: &Json, program: &Program) -> FragmentEffects {
    let row = story["symbols"].as_array().into_iter().flatten().find(|symbol| symbol["name"] == WRAPPER && symbol["kind"] == "movement").map(|symbol| &symbol["effects"]);
    let Some(row) = row else { return FragmentEffects::default() };
    let functions: HashMap<&str, Span> = program
        .statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Movement(function) => Some((function.name.as_str(), function.span)),
            _ => None,
        })
        .collect();
    let nodes: Vec<(&Json, Span)> = story["nodes"].as_array().into_iter().flatten().filter_map(|node| Some((node, span_of(node)?))).collect();
    let mut reached: Vec<Span> = functions.get(WRAPPER).copied().into_iter().collect();
    let mut seen = vec![WRAPPER];
    let mut next = 0;
    while let Some(function) = reached.get(next).copied() {
        next += 1;
        for (node, _) in nodes.iter().filter(|(node, span)| node["kind"] == "call" && node["isMovement"] == true && inside(*span, function)) {
            let Some(callee) = node["callee"].as_str() else { continue };
            if let Some(span) = functions.get(callee).filter(|_| !seen.contains(&callee)) {
                seen.push(callee);
                reached.push(*span);
            }
        }
    }
    let fires = nodes.iter().any(|(node, span)| node["kind"] == "fire" && reached.iter().any(|function| inside(*span, *function)));
    FragmentEffects {
        reads: names(row, "reads"),
        writes: names(row, "writes"),
        ai: row["ai"] == true,
        now: row["now"] == true,
        suspends: row["suspend"] == true,
        fires,
        partial: row["partial"] == true,
    }
}
