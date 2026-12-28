//! One build, two runs of a program: what the run that paused must share
//! with the run that did not.
//!
//! Five streams, each the segments' laid end to end in the order the host
//! saw them: what the run ended with, its writes, what it spent, its
//! requests to the host, its trace. Where a stream differs across a pause
//! by design, a contract line says so, and that line is an entry of
//! `known-differences.json`, which this file reads: the entry names the
//! stream, the items it applies to and what it does to them, and it is
//! applied to both runs alike. Anything else that differs is a finding. A
//! finding also gets an entry, saying so, so that it is named and counted
//! rather than lost; it is never met by loosening a general rule.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value as Json, json};

use crate::pause::{Run, trace_entries};

pub const STREAMS: [&str; 5] = ["ends", "writes", "costs", "requests", "trace"];

fn decoded(value: &Json) -> Json {
    movement_engine::env::decode(value).map(|js| movement_engine::env::json_of_js(&js)).unwrap_or_else(|_| value.clone())
}

/// What one kind of difference does to the items it applies to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// Taken out of the stream.
    Drop,
    /// The member at `member` taken out of each.
    DropMember,
    /// Kept only where it first appears: a repeat is set aside.
    FirstOfEach,
    /// An adapter call names its record by the segment's handle: the handle
    /// is replaced by the record it stands for.
    PositionByHandle,
    /// A `return` of a function a wake came back inside, set aside in both runs.
    ReturnOfResumedFrame,
    /// An `assign` at a statement whose join a woken branch closed, set aside in both runs.
    AssignOfJoinedStatement,
    /// Entries inside a branch compared address by address, the rest in one sequence.
    ByAddress,
    /// Compared in any order when the paused run's branches parked apart (it recorded a join).
    AnyOrderWhenJoined,
}

impl Rule {
    fn read(name: &str) -> Rule {
        match name {
            "drop" => Rule::Drop,
            "drop-member" => Rule::DropMember,
            "first-of-each" => Rule::FirstOfEach,
            "position-by-handle" => Rule::PositionByHandle,
            "return-of-resumed-frame" => Rule::ReturnOfResumedFrame,
            "assign-of-joined-statement" => Rule::AssignOfJoinedStatement,
            "by-address" => Rule::ByAddress,
            "any-order-when-joined" => Rule::AnyOrderWhenJoined,
            other => panic!("known-differences.json names no rule `{other}`"),
        }
    }
}

/// One kind of difference a pause makes.
pub struct Known {
    pub id: String,
    pub stream: String,
    rule: Rule,
    /// What an item must hold, member by member, for the entry to apply.
    matches: Json,
    member: Option<String>,
    /// The contract line that says so, or the finding it is.
    pub contract: String,
    pub reason: String,
}

pub fn known() -> Vec<Known> {
    let list: Json = serde_json::from_str(include_str!("known-differences.json")).expect("the known differences are JSON");
    list.as_array()
        .expect("the known differences are a list")
        .iter()
        .map(|k| {
            let text = |key: &str| k[key].as_str().unwrap_or_else(|| panic!("a known difference's `{key}`: {k}")).to_string();
            let known = Known {
                id: text("id"),
                stream: text("stream"),
                rule: Rule::read(&text("rule")),
                matches: k.get("matches").cloned().unwrap_or(json!({})),
                member: k.get("member").and_then(Json::as_str).map(String::from),
                contract: text("contract"),
                reason: text("reason"),
            };
            assert!(STREAMS.contains(&known.stream.as_str()), "{}: no stream `{}`", known.id, known.stream);
            known
        })
        .collect()
}

/// `item` holds every member `pattern` names, with the same value (a
/// pattern's string with a `*` in it matched as `glob` says).
fn fits(item: &Json, pattern: &Json) -> bool {
    match (item, pattern) {
        (_, Json::Object(members)) => members.iter().all(|(k, p)| fits(item.get(k).unwrap_or(&Json::Null), p)),
        (Json::String(s), Json::String(p)) if p.contains('*') => glob(s.as_bytes(), p.as_bytes()),
        _ => item == pattern,
    }
}

/// `*` matches any run of characters within one step of an address (no
/// `.`), `**` any run at all.
fn glob(text: &[u8], pattern: &[u8]) -> bool {
    match pattern {
        [] => text.is_empty(),
        [b'*', b'*', rest @ ..] => (0..=text.len()).any(|i| glob(&text[i..], rest)),
        [b'*', rest @ ..] => (0..=text.iter().position(|&c| c == b'.').unwrap_or(text.len())).any(|i| glob(&text[i..], rest)),
        [c, rest @ ..] => text.first() == Some(c) && glob(&text[1..], rest),
    }
}

/// The segments' streams laid end to end, before any known difference.
pub struct View {
    pub streams: BTreeMap<&'static str, Vec<Json>>,
    /// Each segment's adapter calls with their records in place of handles.
    resolved: Vec<Json>,
}

pub fn view(run: &Run) -> View {
    let mut streams: BTreeMap<&'static str, Vec<Json>> = STREAMS.iter().map(|s| (*s, Vec::new())).collect();
    let mut resolved = Vec::new();
    for segment in &run.segments {
        let done = &segment.driven.done;
        if let Some(writes) = done.pointer("/result/writes").or_else(|| done.pointer("/failed/result/writes")) {
            streams.get_mut("writes").unwrap().extend(decoded(writes).as_array().cloned().unwrap_or_default());
        }
        if let Some(cost) = done.get("cost").and_then(Json::as_array) {
            streams.get_mut("costs").unwrap().extend(cost.iter().cloned());
        }
        if done.pointer("/result/parked") != Some(&json!(true)) {
            let mut end = done.clone();
            if let Some(end) = end.as_object_mut() {
                end.remove("cost");
            }
            if let Some(result) = end.get_mut("result").and_then(Json::as_object_mut) {
                result.remove("writes");
            }
            streams.get_mut("ends").unwrap().push(end);
        }
        let mut positions: BTreeMap<u64, Json> = BTreeMap::new();
        for request in &segment.driven.requests {
            if request["f"] == "trace" {
                continue;
            }
            let mut request = request.clone();
            // A request's number is its place in its own segment.
            request.as_object_mut().map(|r| r.remove("id"));
            // A park's state is compared as the value it encodes.
            if let Some(state) = request["a"].get("state").map(decoded) {
                request["a"]["state"] = state;
            }
            let mut by_record = request.clone();
            if let Some(handle) = request["a"]["positionRef"].as_u64() {
                if let Some(position) = request["a"].get("position") {
                    positions.insert(handle, position.clone());
                }
                let args = by_record["a"].as_object_mut().unwrap();
                args.remove("positionRef");
                args.insert("position".into(), positions.get(&handle).cloned().unwrap_or(Json::Null));
            }
            resolved.push(by_record);
            streams.get_mut("requests").unwrap().push(request);
        }
        streams.get_mut("trace").unwrap().extend(trace_entries(&segment.driven));
    }
    View { streams, resolved }
}

/// What the paused run did that some rules are scoped by.
struct Context {
    /// Each `suspendAt` address it woke at.
    resumed: BTreeSet<String>,
    /// Each join frame it recorded, by its address.
    joined: BTreeSet<String>,
}

fn context(paused: &Run) -> Context {
    let resumed = paused.segments.iter().flat_map(|s| s.spent.iter().cloned()).collect();
    let joined = paused
        .segments
        .iter()
        .flat_map(|s| &s.driven.requests)
        .filter(|r| r["f"] == "park.sink" && r["m"] == "recordJoin")
        .filter_map(|r| r["a"]["frameAddress"].as_str().map(String::from))
        .collect();
    Context { resumed, joined }
}

/// `stream` with each known difference that applies to it applied.
fn normalised(stream: &str, view: &View, known: &[&Known], context: &Context) -> Vec<Json> {
    let mut items = view.streams[stream].clone();
    // A handle is replaced while every request still stands where the view
    // put it; entries are grouped once every other rule has had its say.
    let mut applying: Vec<&&Known> = known.iter().filter(|k| k.stream == stream).collect();
    applying.sort_by_key(|k| match k.rule {
        Rule::PositionByHandle => 0,
        Rule::ByAddress | Rule::AnyOrderWhenJoined => 2,
        _ => 1,
    });
    for k in applying {
        items = match k.rule {
            Rule::Drop => items.into_iter().filter(|i| !fits(i, &k.matches)).collect(),
            Rule::DropMember => items
                .into_iter()
                .map(|mut i| {
                    if fits(&i, &k.matches) {
                        remove_at(&mut i, k.member.as_deref().expect("a drop-member names its member"));
                    }
                    i
                })
                .collect(),
            Rule::FirstOfEach => {
                let mut seen = BTreeSet::new();
                items.into_iter().filter(|i| !fits(i, &k.matches) || seen.insert(i.to_string())).collect()
            }
            Rule::PositionByHandle => {
                assert_eq!(stream, "requests", "{}: a handle is a request's", k.id);
                assert_eq!(items.len(), view.resolved.len(), "{}: apply it before any rule that drops a request", k.id);
                items.into_iter().zip(&view.resolved).map(|(i, r)| if fits(&i, &k.matches) { r.clone() } else { i }).collect()
            }
            Rule::ReturnOfResumedFrame => items
                .into_iter()
                .filter(|i| {
                    let frame = i["frame"].as_str().unwrap_or_default();
                    !(fits(i, &k.matches) && !frame.is_empty() && context.resumed.iter().any(|a| a.starts_with(&format!("{frame}."))))
                })
                .collect(),
            Rule::AssignOfJoinedStatement => items
                .into_iter()
                .filter(|i| !(fits(i, &k.matches) && i["address"].as_str().is_some_and(|a| context.joined.contains(a))))
                .collect(),
            Rule::AnyOrderWhenJoined => {
                if !context.joined.is_empty() {
                    items.sort_by_cached_key(|i| i.to_string());
                }
                items
            }
            Rule::ByAddress => {
                let in_branch = |address: &str| address.split('.').any(|s| s.starts_with('i') || s.starts_with('b'));
                let (mut rest, mut groups) = (Vec::new(), BTreeMap::<String, Vec<Json>>::new());
                for item in items {
                    match item["address"].as_str().filter(|a| in_branch(a)) {
                        Some(address) => groups.entry(address.to_string()).or_default().push(item),
                        None => rest.push(item),
                    }
                }
                rest.extend(groups.into_iter().map(|(address, entries)| json!({ "address": address, "entries": entries })));
                rest
            }
        };
    }
    items
}

fn remove_at(item: &mut Json, pointer: &str) {
    let Some((parent, last)) = pointer.rsplit_once('/') else { return };
    if let Some(Json::Object(members)) = item.pointer_mut(parent) {
        members.remove(last);
    }
}

/// The first place two streams part, as a line a reader can act on.
fn first_difference(stream: &str, a: &[Json], b: &[Json]) -> Option<String> {
    let at = (0..a.len().max(b.len())).find(|&i| a.get(i) != b.get(i))?;
    let show = |x: Option<&Json>| x.map_or("(none)".to_string(), |x| x.to_string().chars().take(400).collect());
    Some(format!("{stream}[{at}] of {} / {}: straight {} | paused {}", a.len(), b.len(), show(a.get(at)), show(b.get(at))))
}

/// Where the paused run parts from the straight run, the known differences
/// applied to both: empty when they agree. `known` is the list in force.
pub fn differences(straight: &Run, paused: &Run, known: &[&Known]) -> Vec<String> {
    let (a, b) = (view(straight), view(paused));
    let context = context(paused);
    STREAMS
        .iter()
        .filter_map(|stream| first_difference(stream, &normalised(stream, &a, known, &context), &normalised(stream, &b, known, &context)))
        .collect()
}
