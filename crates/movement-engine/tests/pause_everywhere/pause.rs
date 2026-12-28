//! A program's run as a chain of segments: straight (only its own waits
//! woken), paused at every point at once, or paused at one point alone.
//!
//! How the points are found: the straight run records at `values`, where
//! every entry made inside a statement carries the statement's address
//! (run-trace.md, "Places and addresses"). Each `statement` entry's address
//! is a point before a statement; each `c k` step any address passes
//! through (a function's `frame`, a collection op's `block`) is a point
//! before that call. A call the trace shows nothing of (a plugin's, say) is
//! found while paused: a statement's `c0` is always handed, and a pause
//! before its `c k` hands its `c k+1`. Every address is handed at once; the
//! engine suspends at the first one it reaches, once.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value as Json, json};

use crate::corpus::Program;
use crate::host::{self, Driven, Kept};

/// How many members of a collection op or a walk the trace names, and so
/// how many members' points are handed (the trace's `maxIterations`).
pub const MEMBERS_NAMED: usize = 20;

/// Waits of the program's own, woken one inside another, at most.
const WAITS_DEEP: usize = 4;

/// Segments one run may take before it is cut short.
const MAX_SEGMENTS: usize = 3000;

const NOWHERE: &str = "has nowhere durable to park";

pub fn with_recording(input: &Json) -> Json {
    let mut input = input.clone();
    input["recording"] = json!({ "level": "values", "maxIterations": MEMBERS_NAMED });
    input
}

/// One segment as the host saw it.
pub struct Segment {
    /// Where it sits in the run: `0`, then each wake's park beneath it (`0/1`).
    pub label: String,
    /// The state it woke from, as the host handed it back; none for the first.
    pub resume: Option<Json>,
    /// Whether it re-entered the parked statement (a suspension's wake).
    pub reenter: bool,
    /// What the host kept for the run before it, when it kept anything.
    pub kept: Option<Json>,
    /// The addresses it was handed (`suspendAt`).
    pub suspend_at: Vec<String>,
    pub driven: Driven,
    /// The `suspendAt` address each suspension it committed spent, in order.
    pub spent: Vec<String>,
}

pub struct Run {
    pub segments: Vec<Segment>,
    /// Addresses handed that the engine could not park at, with the
    /// failure the run gave, each removed and the segment run again.
    pub refused: Vec<(String, String)>,
    /// Every address handed, in the order it was first handed.
    pub handed: Vec<String>,
    pub cut_short: bool,
}

/// What the straight run's trace names as places to pause.
#[derive(Default)]
pub struct Points {
    pub statements: BTreeSet<String>,
    pub calls: BTreeSet<String>,
    /// A `c k` address to what the trace says runs there: a function's
    /// name, or a collection op's (`map`).
    pub call_kinds: BTreeMap<String, String>,
    /// Each statement that walks a connected system (a `block` at its own address).
    pub walks: BTreeSet<String>,
    /// Members of collection ops and walks the trace follows no further
    /// (`positions` past `recorded`), whose points are not named.
    pub members_past_the_cap: usize,
}

const COLLECTION_OPS: &[&str] = &["map", "filter", "reduce", "sort", "List.groupBy", "List.keyBy"];

/// What kind of place `address` is, by its steps and what the straight trace said ran there.
pub fn kind_of(address: &str, points: &Points) -> &'static str {
    let steps: Vec<&str> = address.split('.').collect();
    let last = steps.last().copied().unwrap_or_default();
    // Inside a function a walk's WHERE or ORDER BY calls: a `c` step off a walk's statement.
    let in_walk_head = (1..steps.len()).any(|i| steps[i].starts_with('c') && points.walks.contains(&steps[..i].join(".")));
    if last.starts_with('c') {
        if in_walk_head && points.walks.contains(&steps[..steps.len() - 1].join(".")) {
            return "before a call a walk's WHERE or ORDER BY makes";
        }
        if in_walk_head {
            return "before a call inside a function a walk's WHERE or ORDER BY calls";
        }
        return match points.call_kinds.get(address).map(String::as_str) {
            Some(op) if COLLECTION_OPS.contains(&op) || op.starts_with("List.") || op.starts_with("Number.") || op.starts_with("Text.") => "before a collection function's call",
            Some(_) => "before a function's call",
            None => "before a call the trace names nothing of (a plugin's, a nested call's)",
        };
    }
    if in_walk_head {
        return "before a statement of a function a walk's WHERE or ORDER BY calls";
    }
    let context = steps.iter().rposition(|s| !s.starts_with('s')).map(|i| (i, steps[i]));
    match context {
        None => "before a statement of the run's own body",
        Some((_, step)) if step.starts_with('c') => "before a statement of a function's body",
        Some((_, step)) if step.starts_with('b') => "before a statement of an `if` arm or a parallel arm",
        Some((i, _)) if i > 0 && steps[i - 1].starts_with('c') => "before a statement of a collection function's member",
        Some(_) => "before a statement of a walk's block, in one iteration",
    }
}

pub fn trace_entries(segment: &Driven) -> Vec<Json> {
    segment
        .requests
        .iter()
        .filter(|r| r["f"] == "trace")
        .flat_map(|r| {
            let entries = movement_engine::env::decode(&r["a"]["entries"]).map(|js| movement_engine::env::json_of_js(&js)).unwrap_or(Json::Null);
            entries.as_array().cloned().unwrap_or_default()
        })
        .collect()
}

/// Each prefix of `address` that ends in a `c k` step.
fn call_prefixes(address: &str) -> Vec<String> {
    let steps: Vec<&str> = address.split('.').collect();
    (0..steps.len()).filter(|&i| steps[i].starts_with('c')).map(|i| steps[..=i].join(".")).collect()
}

pub fn points_of(straight: &Run) -> Points {
    let mut points = Points::default();
    for segment in &straight.segments {
        for entry in trace_entries(&segment.driven) {
            let address = entry["address"].as_str().unwrap_or_default();
            if entry["kind"] == "statement" && !address.is_empty() {
                points.statements.insert(address.to_string());
            }
            for place in [address, entry["frame"].as_str().unwrap_or_default()] {
                for call in call_prefixes(place) {
                    points.calls.insert(call);
                }
            }
            let named = match entry["kind"].as_str() {
                Some("call") => entry["frame"].as_str().zip(entry["callee"].as_str()),
                Some("block") => Some(address).zip(entry["root"].as_str()),
                _ => None,
            };
            if let Some((at, what)) = named.filter(|(at, _)| at.rsplit('.').next().is_some_and(|s| s.starts_with('c'))) {
                points.call_kinds.insert(at.to_string(), what.to_string());
            }
            if entry["kind"] == "block" {
                let ran = entry["positions"].as_u64().unwrap_or(0);
                let followed = entry["recorded"].as_u64().unwrap_or(ran);
                points.members_past_the_cap += ran.saturating_sub(followed) as usize;
                if address.rsplit('.').next().is_some_and(|s| s.starts_with('s')) {
                    points.walks.insert(address.to_string());
                }
            }
        }
    }
    points
}

/// The `suspendAt` address a suspension at `leaf` spent: the statement
/// itself, else the first of its calls still handed. A statement is judged
/// before its calls, and its calls are opened in the order they are
/// numbered, each judged once, so the lowest still handed is the one met.
pub fn spent_at(leaf: &str, pending: &BTreeSet<String>) -> Option<String> {
    if pending.contains(leaf) {
        return Some(leaf.to_string());
    }
    let prefix = format!("{leaf}.c");
    pending
        .iter()
        .filter_map(|a| a.strip_prefix(&prefix).and_then(|k| k.parse::<usize>().ok()).map(|k| (k, a)))
        .min_by_key(|(k, _)| *k)
        .map(|(_, a)| a.clone())
}

fn next_call(address: &str) -> Option<String> {
    let (statement, k) = address.rsplit_once(".c")?;
    let k: usize = k.parse().ok()?;
    Some(format!("{statement}.c{}", k + 1))
}

/// The address a run that could not park names (`… suspend at '<address>'
/// and has nowhere durable to park`), with the failure's code.
fn refused_at(done: &Json) -> Option<(String, String)> {
    let text = done.to_string();
    let at = text.find(NOWHERE)?;
    let head = &text[..at];
    let end = head.rfind('\'')?;
    let start = head[..end].rfind('\'')?;
    let code = done.pointer("/thrown/code").or_else(|| done.pointer("/failed/error/code")).and_then(Json::as_str).unwrap_or("?");
    Some((head[start + 1..end].to_string(), code.to_string()))
}

fn hand(address: String, pending: &mut BTreeSet<String>, handed: &mut Vec<String>) {
    if !handed.contains(&address) {
        handed.push(address.clone());
        pending.insert(address);
    }
}

/// How the run is paused.
pub enum Pausing<'a> {
    /// Only the program's own waits.
    Straight,
    /// At every point at once, calls past the last the trace names found on the way.
    Everywhere(&'a Points),
    /// At one address, once.
    Alone(&'a str),
}

/// A segment's input: the run's first input (recording set), woken from
/// `resume` when there is one, handed `suspend_at`.
pub fn segment_input(start: &Json, resume: Option<&Json>, reenter: bool, suspend_at: &[String]) -> Json {
    let mut input = start.clone();
    if let Some(state) = resume {
        input["resume"] = if reenter { json!({ "state": state, "reenter": true }) } else { json!({ "state": state }) };
    }
    input["suspendAt"] = json!(suspend_at);
    input
}

pub fn run(program: &Program, pausing: Pausing) -> Run {
    let start = with_recording(&program.input);
    let mut pending: BTreeSet<String> = BTreeSet::new();
    let mut handed: Vec<String> = Vec::new();
    let frontier = matches!(pausing, Pausing::Everywhere(_));
    match pausing {
        Pausing::Straight => {}
        Pausing::Alone(address) => hand(address.to_string(), &mut pending, &mut handed),
        Pausing::Everywhere(points) => {
            for statement in &points.statements {
                hand(statement.clone(), &mut pending, &mut handed);
                hand(format!("{statement}.c0"), &mut pending, &mut handed);
            }
            for call in &points.calls {
                hand(call.clone(), &mut pending, &mut handed);
            }
        }
    }
    let mut kept = Kept::default();
    let mut segments = Vec::new();
    let mut refused = Vec::new();
    let mut cut_short = false;
    // Woken depth first, the latest park first, as one host's queue would.
    let mut queue: Vec<(String, Option<Json>, bool, usize)> = vec![("0".into(), None, false, 0)];
    while let Some((label, resume, reenter, waits)) = queue.pop() {
        if segments.len() >= MAX_SEGMENTS {
            cut_short = true;
            break;
        }
        let (driven, suspend_at, kept_before) = loop {
            let before = kept.clone();
            let suspend_at: Vec<String> = pending.iter().cloned().collect();
            let driven = host::drive(&segment_input(&start, resume.as_ref(), reenter, &suspend_at), &mut kept);
            let kept_before = (!before.is_empty()).then(|| before.to_json());
            let Some((leaf, why)) = refused_at(&driven.done) else { break (driven, suspend_at, kept_before) };
            let Some(address) = spent_at(&leaf, &pending) else { break (driven, suspend_at, kept_before) };
            pending.remove(&address);
            refused.push((address, why));
            kept = before;
        };
        let mut spent = Vec::new();
        let mut wakes = Vec::new();
        for (k, (method, args)) in driven.parks.iter().enumerate() {
            match method.as_str() {
                "commitSuspension" => {
                    let leaf = args["address"].as_str().unwrap_or_default();
                    if let Some(address) = spent_at(leaf, &pending) {
                        pending.remove(&address);
                        if frontier && let Some(next) = next_call(&address) {
                            hand(next, &mut pending, &mut handed);
                        }
                        spent.push(address);
                    }
                    wakes.push((format!("{label}/{k}"), Some(args["state"].clone()), true, waits));
                }
                "commitTimerPark" | "commitAwaitPark" if waits < WAITS_DEEP => {
                    wakes.push((format!("{label}/{k}"), Some(args["state"].clone()), false, waits + 1));
                }
                _ => {}
            }
        }
        segments.push(Segment { label, resume, reenter, kept: kept_before, suspend_at, driven, spent });
        queue.extend(wakes.into_iter().rev());
    }
    Run { segments, refused, handed, cut_short }
}
