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
pub(crate) fn of(story: &Json, program: &Program) -> Option<FragmentEffects> {
    let row = story["symbols"].as_array().into_iter().flatten().find(|symbol| symbol["name"] == WRAPPER && symbol["kind"] == "movement").map(|symbol| &symbol["effects"]);
    // No entry is not "no effects": the caller learns the story could not say.
    let row = row?;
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
    Some(FragmentEffects {
        reads: names(row, "reads"),
        writes: names(row, "writes"),
        ai: row["ai"] == true,
        now: row["now"] == true,
        suspends: row["suspend"] == true,
        fires,
        partial: row["partial"] == true,
    })
}

#[cfg(test)]
mod tests {
    use movement_checker::host::native::NativeZones;
    use movement_checker::{CheckOptions, query};
    use serde_json::json;

    use super::super::fixture;
    use super::*;

    fn program(text: &str) -> Program {
        movement_parser::stmt::parse_program(text, false).unwrap()
    }

    #[test]
    fn a_story_with_no_entry_for_the_wrapper_says_nothing_rather_than_no_effects() {
        let program = program("function lf_fragment() {\nreturn 1\n}\n");
        assert_eq!(of(&json!({ "symbols": [], "nodes": [] }), &program), None);
    }

    // The reader keys on the story's names: this fails loudly if they move.
    #[test]
    fn the_checker_s_story_carries_the_wrapper_s_reads_and_writes() {
        let program = program(
            "billing = connect `@acme/billing` using acme_billing\nfunction lf_fragment(i: <billing-[:Invoice]->>) {\nwrite i { Status: \"sent\" }\nreturn count(i-[:Documents]->)\n}\n",
        );
        let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &NativeZones };
        let (_, story) = query::analyze_with_story(&program, fixture::scope().catalog.snapshot(), options);
        let effects = of(&story.to_json(), &program).expect("the story has the wrapper's entry");
        assert_eq!(effects.reads, ["billing"]);
        assert_eq!(effects.writes, ["billing"]);
    }
}
