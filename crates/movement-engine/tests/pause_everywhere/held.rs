//! How the scripted host asks the engine to hand over its trace, and the
//! comparison of a held trace with one handed over after each statement.
//!
//! `PAUSE_EVERYWHERE_HAND_OVER` chooses, for every segment:
//!
//! - absent: the input names no hand over, so the engine's own default;
//! - `eachStatement`: the input asks for a hand over after each statement;
//! - `held`: every segment is driven twice from the same input and the same
//!   kept store, once held and once after each statement, and the two are
//!   compared (`differences`). The run goes on from the held drive's store
//!   and saved states; what a transcript hashes of its output is the
//!   drive after each statement, so a transcript written held compares
//!   with one written by a build that hands over after each statement,
//!   and the held drive is held to that one by the comparison.

use serde_json::{Value as Json, json};

use crate::host::{self, Driven, Kept};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandOver {
    EngineDefault,
    EachStatement,
    Held,
}

impl HandOver {
    pub fn from_env() -> HandOver {
        match std::env::var("PAUSE_EVERYWHERE_HAND_OVER").ok().as_deref() {
            None | Some("") => HandOver::EngineDefault,
            Some("eachStatement") => HandOver::EachStatement,
            Some("held") => HandOver::Held,
            Some(other) => panic!("PAUSE_EVERYWHERE_HAND_OVER is `eachStatement` or `held`, not `{other}`"),
        }
    }
}

fn asking(input: &Json, hand_over: &str) -> Json {
    let mut input = input.clone();
    input["traceHandOver"] = json!(hand_over);
    input
}

/// One segment driven as `hand_over` asks, and for `Held` the first way
/// the held drive differs from the drive after each statement.
pub fn drive(input: &Json, kept: &mut Kept, hand_over: HandOver) -> (Driven, Option<String>) {
    match hand_over {
        HandOver::EngineDefault => (host::drive(input, kept), None),
        HandOver::EachStatement => (host::drive(&asking(input, "eachStatement"), kept), None),
        HandOver::Held => {
            let mut each_kept = kept.clone();
            let each = host::drive(&asking(input, "eachStatement"), &mut each_kept);
            let held = host::drive(&asking(input, "held"), kept);
            let difference = differences(&held, &each);
            (Driven { parks: held.parks, ..each }, difference)
        }
    }
}

/// The entries a request handed over, off the eval wire; none for a request
/// of another family.
fn entries_of(request: &Json) -> Vec<Json> {
    if request["f"] != "trace" {
        return Vec::new();
    }
    let entries = movement_engine::env::decode(&request["a"]["entries"]).map(|js| movement_engine::env::json_of_js(&js)).unwrap_or(Json::Null);
    entries.as_array().cloned().unwrap_or_default()
}

/// Each request other than a trace hand over, without its number, with how
/// many entries the host had been handed, and had answered the hand over
/// of, when the engine sent it.
fn others_with_entries_before(driven: &Driven) -> Vec<(Json, usize)> {
    let handed: Vec<usize> = driven.requests.iter().map(|r| entries_of(r).len()).collect();
    driven
        .requests
        .iter()
        .zip(&driven.sent_after)
        .filter(|(r, _)| r["f"] != "trace")
        .map(|(r, &answered)| (json!({ "f": r["f"], "m": r["m"], "a": r["a"] }), handed[..answered].iter().sum()))
        .collect()
}

/// How `held` differs from `each`, the same segment handed over after each
/// statement, or nothing. It passes only if the requests other than the
/// trace are the same, in the same order, with the same bodies; the
/// entries of all hand overs joined end to end are the same; before each
/// of those requests but the cancel gate's ask, the host had been handed at
/// least as many entries as it had by then after each statement; and the
/// segment ends the same and saves the same states.
pub fn differences(held: &Driven, each: &Driven) -> Option<String> {
    if held.done != each.done {
        return Some(format!("held: the segment ends otherwise: {}", crate::transcript::first_json_difference(&each.done, &held.done, "")));
    }
    let (held_others, each_others) = (others_with_entries_before(held), others_with_entries_before(each));
    if let Some(k) = (0..held_others.len().max(each_others.len())).find(|&k| held_others.get(k).map(|o| &o.0) != each_others.get(k).map(|o| &o.0)) {
        let shown = |o: Option<&(Json, usize)>| o.map_or("none".to_string(), |(r, _)| r.to_string().chars().take(300).collect());
        return Some(format!("held: request {k} other than the trace differs: {} | {}", shown(each_others.get(k)), shown(held_others.get(k))));
    }
    let (held_entries, each_entries): (Vec<Json>, Vec<Json>) = (held.requests.iter().flat_map(entries_of).collect(), each.requests.iter().flat_map(entries_of).collect());
    if held_entries != each_entries {
        let k = (0..held_entries.len().max(each_entries.len())).find(|&k| held_entries.get(k) != each_entries.get(k)).unwrap_or(0);
        return Some(format!("held: trace entry {k} differs ({} entries | {} held): {:?} | {:?}", each_entries.len(), held_entries.len(), each_entries.get(k), held_entries.get(k)));
    }
    // The ask whether the run was cancelled is the one request a held trace
    // need not go before: it reads nothing the trace says.
    let short = |((request, h), (_, e)): &(&(Json, usize), &(Json, usize))| request["f"] != "control.cancel" && h < e;
    if let Some(((request, held_before), (_, each_before))) = held_others.iter().zip(&each_others).find(short) {
        return Some(format!("held: {held_before} entries handed before {} {}, {each_before} after each statement", request["f"], request["m"]));
    }
    if held.parks != each.parks {
        let k = (0..held.parks.len().max(each.parks.len())).find(|&k| held.parks.get(k) != each.parks.get(k)).unwrap_or(0);
        return Some(format!("held: saved state {k} differs"));
    }
    None
}
