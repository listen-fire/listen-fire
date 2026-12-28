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
//!
//! A program with more points than its cap is handed a spread of them: the
//! cap shared out over the kinds of point, each kind's share taken evenly
//! along its list. A capped program finds no calls on the way.
//!
//! A segment's output is hashed as it ends and only its streams' items are
//! kept (`within::View`); its saved states go to the `Keep` as they are made.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value as Json, json};

use crate::corpus::Program;
use crate::host::{Driven, Kept};
use crate::within::{Context, Known, View};

/// How many members of a collection op or a walk the trace names, and so
/// how many members' points are handed (the trace's `maxIterations`).
pub const MEMBERS_NAMED: usize = 20;

/// Waits of the program's own, woken one inside another, at most.
const WAITS_DEEP: usize = 4;

/// Segments one run may take before it is cut short.
const MAX_SEGMENTS: usize = 3000;

const NOWHERE: &str = "has nowhere durable to park";

/// Where a run's saved states and outputs go, each named by its hash.
pub trait Keep {
    fn state(&mut self, text: String) -> String;
    fn output(&mut self, text: String) -> String;
}

pub fn with_recording(input: &Json) -> Json {
    let mut input = input.clone();
    input["recording"] = json!({ "level": "values", "maxIterations": MEMBERS_NAMED });
    input
}

/// One segment as the host saw it, its output reduced to hashes.
pub struct Segment {
    /// Where it sits in the run: `0`, then each wake's park beneath it (`0/1`).
    pub label: String,
    /// The hash of the state it woke from; none for the first.
    pub resume: Option<String>,
    /// Whether it re-entered the parked statement (a suspension's wake).
    pub reenter: bool,
    /// The `spend` it was handed, for a program run under a cost cap.
    pub spend: Option<Json>,
    /// The hash of what the host kept for the run before it, when it kept anything.
    pub kept: Option<String>,
    /// The addresses it was handed (`suspendAt`).
    pub suspend_at: Vec<String>,
    /// The hash of its output: its `done` and every request the host saw.
    pub out: String,
    /// Each park it committed: its sink method, its address, the hash of its state.
    pub parks: Vec<(String, Json, String)>,
    /// The `suspendAt` address each suspension it committed spent, in order.
    pub spent: Vec<String>,
    /// Each join frame it recorded.
    pub joined: Vec<String>,
}

pub struct Run {
    pub segments: Vec<Segment>,
    /// Addresses handed that the engine could not park at, with the
    /// failure the run gave, each removed and the segment run again.
    pub refused: Vec<(String, String)>,
    /// Every address handed, in the order it was first handed.
    pub handed: Vec<String>,
    pub cut_short: bool,
    pub view: View,
    /// What the run's trace names as places to pause.
    pub points: Points,
    /// The program's own waits it woke.
    pub own_waits: usize,
    /// Each segment's held trace that differs from its trace handed over
    /// after each statement (crate::held), by the segment's label.
    pub held: Vec<String>,
}

impl Run {
    /// What the run did that the comparison's rules are scoped by.
    pub fn context(&self) -> Context {
        Context {
            resumed: self.segments.iter().flat_map(|s| s.spent.iter().cloned()).collect(),
            joined: self.segments.iter().flat_map(|s| s.joined.iter().cloned()).collect(),
        }
    }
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
    /// Where each statement's text starts (line, column), by the statement's address.
    pub places: BTreeMap<String, (u64, u64)>,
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

impl Points {
    fn add(&mut self, trace: &[Json]) {
        for entry in trace {
            let address = entry["address"].as_str().unwrap_or_default();
            if entry["kind"] == "statement" && !address.is_empty() {
                self.statements.insert(address.to_string());
                if let Some((line, col)) = entry["place"]["line"].as_u64().zip(entry["place"]["col"].as_u64()) {
                    self.places.insert(address.to_string(), (line, col));
                }
            }
            for place in [address, entry["frame"].as_str().unwrap_or_default()] {
                for call in call_prefixes(place) {
                    self.calls.insert(call);
                }
            }
            let named = match entry["kind"].as_str() {
                Some("call") => entry["frame"].as_str().zip(entry["callee"].as_str()),
                Some("block") => Some(address).zip(entry["root"].as_str()),
                _ => None,
            };
            if let Some((at, what)) = named.filter(|(at, _)| at.rsplit('.').next().is_some_and(|s| s.starts_with('c'))) {
                self.call_kinds.insert(at.to_string(), what.to_string());
            }
            if entry["kind"] == "block" {
                let ran = entry["positions"].as_u64().unwrap_or(0);
                let followed = entry["recorded"].as_u64().unwrap_or(ran);
                self.members_past_the_cap += ran.saturating_sub(followed) as usize;
                if address.rsplit('.').next().is_some_and(|s| s.starts_with('s')) {
                    self.walks.insert(address.to_string());
                }
            }
        }
    }

    /// Every address to hand, in the order handed: each statement and its
    /// `c0`, then each call.
    pub fn all(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut all = Vec::new();
        let statements = self.statements.iter().flat_map(|s| [s.clone(), format!("{s}.c0")]);
        for address in statements.chain(self.calls.iter().cloned()) {
            if seen.insert(address.clone()) {
                all.push(address);
            }
        }
        all
    }
}

/// At most `cap` of `points`' addresses: all when they fit, else the cap
/// shared out over the kinds of point (a kind with fewer than its share
/// gives the rest to the others), each kind's share spread evenly along it.
pub fn spread(points: &Points, cap: usize) -> Vec<String> {
    let all = points.all();
    if all.len() <= cap {
        return all;
    }
    let mut by_kind: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for address in all {
        by_kind.entry(kind_of(&address, points)).or_default().push(address);
    }
    let mut kinds: Vec<(&str, Vec<String>)> = by_kind.into_iter().collect();
    kinds.sort_by_key(|(kind, list)| (list.len(), *kind));
    let (mut left, mut chosen) = (cap, Vec::new());
    for (i, (_, list)) in kinds.iter().enumerate() {
        let take = list.len().min(left / (kinds.len() - i));
        left -= take;
        chosen.extend((0..take).map(|j| list[j * list.len() / take].clone()));
    }
    chosen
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
    /// At every address of `at` at once; with `frontier`, calls past the
    /// last the trace names are found on the way.
    Everywhere { at: &'a [String], frontier: bool },
    /// At one address, once.
    Alone(&'a str),
}

/// What a segment wakes from.
pub struct Wake<'a> {
    pub state: &'a Json,
    pub reenter: bool,
}

/// A segment's input: the run's first input (recording set), woken from
/// `wake` when there is one, handed `suspend_at` and, under a cost cap, `spend`.
pub fn segment_input(start: &Json, wake: Option<Wake>, spend: Option<&Json>, suspend_at: &[String]) -> Json {
    let mut input = start.clone();
    if let Some(wake) = wake {
        input["resume"] = if wake.reenter { json!({ "state": wake.state, "reenter": true }) } else { json!({ "state": wake.state }) };
    }
    if let Some(spend) = spend {
        input["spend"] = spend.clone();
    }
    input["suspendAt"] = json!(suspend_at);
    input
}

fn spent_by(done: &Json) -> f64 {
    done.get("cost").and_then(Json::as_array).into_iter().flatten().filter_map(|c| c["microdollars"].as_f64()).sum()
}

/// A wake waiting its turn.
struct Queued {
    label: String,
    wake: Option<(Json, bool)>,
    waits: usize,
    /// The cap's baseline it wakes under (host-families.md:266: a limit
    /// pause's leaves are woken with the run's spend at that moment).
    baseline: f64,
}

/// What a run is written with: where its states and outputs go, the known differences.
pub struct With<'a> {
    pub keep: &'a mut dyn Keep,
    pub known: &'a [&'a Known],
    pub hand_over: crate::held::HandOver,
}

pub fn run(program: &Program, pausing: &Pausing, with: &mut With) -> Run {
    let start = with_recording(&program.input);
    let mut pending: BTreeSet<String> = BTreeSet::new();
    let mut handed: Vec<String> = Vec::new();
    let mut frontier = false;
    match pausing {
        Pausing::Straight => {}
        Pausing::Alone(address) => hand(address.to_string(), &mut pending, &mut handed),
        Pausing::Everywhere { at, frontier: find } => {
            frontier = *find;
            for address in at.iter() {
                hand(address.clone(), &mut pending, &mut handed);
            }
        }
    }
    let cap = program.input.get("spend").cloned();
    let mut spent_so_far = cap.as_ref().and_then(|s| s["priorMicrodollars"].as_f64()).unwrap_or(0.0);
    let mut kept = Kept::new(program.cancel_after);
    let mut out = Run { segments: Vec::new(), refused: Vec::new(), handed: Vec::new(), cut_short: false, view: View::default(), points: Points::default(), own_waits: 0, held: Vec::new() };
    // Woken depth first, the latest park first, as one host's queue would.
    let first_baseline = cap.as_ref().and_then(|s| s["capBaselineMicrodollars"].as_f64()).unwrap_or(0.0);
    let mut queue = vec![Queued { label: "0".into(), wake: None, waits: 0, baseline: first_baseline }];
    while let Some(Queued { label, wake, waits, baseline }) = queue.pop() {
        if out.segments.len() >= MAX_SEGMENTS {
            out.cut_short = true;
            break;
        }
        let spend = cap.as_ref().map(|c| json!({ "priorMicrodollars": spent_so_far, "capBaselineMicrodollars": baseline, "capMicrodollars": c["capMicrodollars"] }));
        let resume = wake.as_ref().map(|(state, _)| with.keep.state(state.to_string()));
        let (driven, suspend_at, kept_before) = loop {
            let before = kept.clone();
            let suspend_at: Vec<String> = pending.iter().cloned().collect();
            let woken = wake.as_ref().map(|(state, reenter)| Wake { state, reenter: *reenter });
            let (driven, held) = crate::held::drive(&segment_input(&start, woken, spend.as_ref(), &suspend_at), &mut kept, with.hand_over);
            let kept_before = (!before.is_empty()).then(|| before.to_json());
            out.held.extend(held.map(|difference| format!("segment {label}: {difference}")));
            let Some((leaf, why)) = refused_at(&driven.done) else { break (driven, suspend_at, kept_before) };
            let Some(address) = spent_at(&leaf, &pending) else { break (driven, suspend_at, kept_before) };
            pending.remove(&address);
            out.refused.push((address, why));
            kept = before;
        };
        spent_so_far += spent_by(&driven.done);
        let limit_paused = driven.parks.iter().any(|(m, _)| m == "commitLimitPause");
        let mut spent = Vec::new();
        let mut wakes = Vec::new();
        let mut parks = Vec::new();
        for (k, (method, args)) in driven.parks.iter().enumerate() {
            parks.push((method.clone(), args["address"].clone(), with.keep.state(args["state"].to_string())));
            match method.as_str() {
                "commitSuspension" => {
                    let leaf = args["address"].as_str().unwrap_or_default();
                    // A leaf a limit pause suspended spent no handed address.
                    if !limit_paused && let Some(address) = spent_at(leaf, &pending) {
                        pending.remove(&address);
                        if frontier && let Some(next) = next_call(&address) {
                            hand(next, &mut pending, &mut handed);
                        }
                        spent.push(address);
                    }
                    let baseline = if limit_paused { spent_so_far } else { baseline };
                    wakes.push(Queued { label: format!("{label}/{k}"), wake: Some((args["state"].clone(), true)), waits, baseline });
                }
                "commitTimerPark" | "commitAwaitPark" if waits < WAITS_DEEP => {
                    out.own_waits += 1;
                    wakes.push(Queued { label: format!("{label}/{k}"), wake: Some((args["state"].clone(), false)), waits: waits + 1, baseline });
                }
                _ => {}
            }
        }
        let joined = driven
            .requests
            .iter()
            .filter(|r| r["f"] == "park.sink" && r["m"] == "recordJoin")
            .filter_map(|r| r["a"]["frameAddress"].as_str().map(String::from))
            .collect();
        let trace = trace_entries(&driven);
        out.points.add(&trace);
        out.view.add(&driven, &trace, with.known);
        let output = with.keep.output(json!({ "done": driven.done, "requests": driven.requests }).to_string());
        drop(driven);
        out.segments.push(Segment { label, resume, reenter: wake.as_ref().is_some_and(|(_, r)| *r), spend, kept: kept_before.map(|k| with.keep.state(k.to_string())), suspend_at, out: output, parks, spent, joined });
        queue.extend(wakes.into_iter().rev());
    }
    out.handed = handed;
    out
}
