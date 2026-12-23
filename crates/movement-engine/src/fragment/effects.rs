//! What a piece may do, read off the story analysis of its generated program.

use serde_json::Value as Json;

use super::FragmentEffects;
use super::wrapper::WRAPPER;

fn names(row: &Json, key: &str) -> Vec<String> {
    row[key].as_array().map(|names| names.iter().filter_map(|name| name.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// The wrapper's effect row. A fire adds nothing else to a row (a fired
/// run is its own); the row names the functions a fire starts, in the
/// wrapper or in any function it calls.
pub(crate) fn of(story: &Json) -> Option<FragmentEffects> {
    let row = story["symbols"].as_array().into_iter().flatten().find(|symbol| symbol["name"] == WRAPPER && symbol["kind"] == "movement").map(|symbol| &symbol["effects"]);
    // No entry is not "no effects": the caller learns the story could not say.
    let row = row?;
    Some(FragmentEffects {
        reads: names(row, "reads"),
        writes: names(row, "writes"),
        ai: row["ai"] == true,
        now: row["now"] == true,
        suspends: row["suspend"] == true,
        fires: !names(row, "fires").is_empty(),
        partial: row["partial"] == true,
    })
}

#[cfg(test)]
mod tests {
    use movement_checker::host::native::NativeZones;
    use movement_checker::{CheckOptions, query};
    use serde_json::json;

    use movement_parser::ast::Program;

    use super::super::fixture;
    use super::*;

    fn program(text: &str) -> Program {
        movement_parser::stmt::parse_program(text, false).unwrap()
    }

    #[test]
    fn a_story_with_no_entry_for_the_wrapper_says_nothing_rather_than_no_effects() {
        assert_eq!(of(&json!({ "symbols": [], "nodes": [] })), None);
    }

    // The reader keys on the story's names: this fails loudly if they move.
    #[test]
    fn the_checker_s_story_carries_the_wrapper_s_reads_and_writes() {
        let program = program(
            "billing = connect `@acme/billing` using acme_billing\nfunction lf_fragment(i: <billing-[:Invoice]->>) {\nwrite i { Status: \"sent\" }\nreturn count(i-[:Documents]->)\n}\n",
        );
        let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &NativeZones };
        let (_, story) = query::analyze_with_story(&program, fixture::scope().catalog.snapshot(), options);
        let effects = of(&story.to_json()).expect("the story has the wrapper's entry");
        assert_eq!(effects.reads, ["billing"]);
        assert_eq!(effects.writes, ["billing"]);
    }
}
