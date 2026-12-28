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
//!
//! A segment's output is reduced to its streams' items as the segment ends
//! and is then let go: each item is kept as its hash, the first characters
//! of its text, and the few members the rules read. The rules that look at
//! one item alone (`drop`, `drop-member`, `position-by-handle`) are applied
//! then, in the file's order; the rules that look across items or at the
//! whole run are applied when two runs are compared.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value as Json, json};

use crate::host::{Driven, sha256};

pub const STREAMS: [&str; 5] = ["ends", "writes", "costs", "requests", "trace"];

/// The characters of an item's text a difference shows.
const PREVIEW: usize = 400;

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
    /// Amounts (`{source, microdollars}`) compared as one total per source.
    TotalBySource,
    /// A finding that stops the paused run where the straight run goes on:
    /// the program is not compared once the paused run holds a matching item,
    /// since everything after it differs for that one reason.
    SetRunAside,
    /// Each list at `member` (a `*` step standing for every member) keeps the
    /// first of equal elements, in order: a repeat is set aside.
    DedupeElements,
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
            "total-by-source" => Rule::TotalBySource,
            "set-run-aside" => Rule::SetRunAside,
            "dedupe-elements" => Rule::DedupeElements,
            other => panic!("known-differences.json names no rule `{other}`"),
        }
    }

    /// Applied to one item as its segment ends.
    fn on_one_item(self) -> bool {
        match self {
            Rule::Drop | Rule::DropMember | Rule::PositionByHandle | Rule::DedupeElements => true,
            Rule::FirstOfEach | Rule::ReturnOfResumedFrame | Rule::AssignOfJoinedStatement | Rule::ByAddress | Rule::AnyOrderWhenJoined | Rule::TotalBySource | Rule::SetRunAside => false,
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

/// The list in force: every entry but those `without` names (by id, to
/// show the difference an entry sets aside).
pub fn known(without: &[String]) -> Vec<Known> {
    let list: Json = serde_json::from_str(include_str!("known-differences.json")).expect("the known differences are JSON");
    list.as_array()
        .expect("the known differences are a list")
        .iter()
        .filter(|k| !without.iter().any(|id| k["id"] == id.as_str()))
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

/// One item of a stream, as kept once its segment has ended.
#[derive(Clone)]
pub struct Item {
    sha: String,
    preview: String,
    address: String,
    frame: String,
    /// The entries (by their place in the list) of the rules applied
    /// later whose `matches` the item fits.
    fits: BTreeSet<usize>,
    /// An amount's source and microdollars.
    amount: Option<(String, f64)>,
}

impl Item {
    fn of(item: &Json, known: &[&Known], stream: &str) -> Item {
        let text = item.to_string();
        Item {
            preview: text.chars().take(PREVIEW).collect(),
            sha: sha256(&text),
            address: item["address"].as_str().unwrap_or_default().to_string(),
            frame: item["frame"].as_str().unwrap_or_default().to_string(),
            fits: known.iter().enumerate().filter(|(_, k)| k.stream == stream && !k.rule.on_one_item() && fits(item, &k.matches)).map(|(i, _)| i).collect(),
            amount: item["source"].as_str().zip(item["microdollars"].as_f64()).map(|(s, m)| (s.to_string(), m)),
        }
    }
}

/// A run's streams, segment after segment, the rules on one item applied.
#[derive(Default)]
pub struct View {
    streams: BTreeMap<&'static str, Vec<Item>>,
    /// The entries (by place) that applied to at least one item.
    applied: BTreeSet<usize>,
}

impl View {
    /// Adds one segment's output; `trace` is its trace's entries, decoded once.
    pub fn add(&mut self, driven: &Driven, trace: &[Json], known: &[&Known]) {
        let mut raw: BTreeMap<&'static str, Vec<Json>> = STREAMS.iter().map(|s| (*s, Vec::new())).collect();
        let done = &driven.done;
        if let Some(writes) = done.pointer("/result/writes").or_else(|| done.pointer("/failed/result/writes")) {
            raw.get_mut("writes").unwrap().extend(decoded(writes).as_array().cloned().unwrap_or_default());
        }
        if let Some(cost) = done.get("cost").and_then(Json::as_array) {
            raw.get_mut("costs").unwrap().extend(cost.iter().cloned());
        }
        if done.pointer("/result/parked") != Some(&json!(true)) {
            let mut end = done.clone();
            if let Some(end) = end.as_object_mut() {
                end.remove("cost");
            }
            // The writes are their own stream, a failed run's too.
            for at in ["/result", "/failed/result"] {
                if let Some(result) = end.pointer_mut(at).and_then(Json::as_object_mut) {
                    result.remove("writes");
                }
            }
            raw.get_mut("ends").unwrap().push(end);
        }
        let by_handle: Vec<usize> = known.iter().enumerate().filter(|(_, k)| k.rule == Rule::PositionByHandle).map(|(i, _)| i).collect();
        let mut positions: BTreeMap<u64, Json> = BTreeMap::new();
        for request in &driven.requests {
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
            if let Some(handle) = request["a"]["positionRef"].as_u64() {
                if let Some(position) = request["a"].get("position") {
                    positions.insert(handle, position.clone());
                }
                if let Some(&k) = by_handle.iter().find(|&&k| fits(&request, &known[k].matches)) {
                    let args = request["a"].as_object_mut().unwrap();
                    args.remove("positionRef");
                    args.insert("position".into(), positions.get(&handle).cloned().unwrap_or(Json::Null));
                    self.applied.insert(k);
                }
            }
            raw.get_mut("requests").unwrap().push(request);
        }
        raw.get_mut("trace").unwrap().extend(trace.iter().cloned());
        for (stream, items) in raw {
            let kept = self.streams.entry(stream).or_default();
            'items: for mut item in items {
                for (k, entry) in known.iter().enumerate().filter(|(_, k)| k.stream == stream) {
                    match entry.rule {
                        Rule::Drop if fits(&item, &entry.matches) => {
                            self.applied.insert(k);
                            continue 'items;
                        }
                        Rule::DedupeElements if fits(&item, &entry.matches) => {
                            let steps: Vec<&str> = entry.member.as_deref().expect("a dedupe-elements names its member").split('/').skip(1).collect();
                            if dedupe_at(&mut item, &steps) {
                                self.applied.insert(k);
                            }
                        }
                        Rule::DropMember if fits(&item, &entry.matches) => {
                            if remove_at(&mut item, entry.member.as_deref().expect("a drop-member names its member")) {
                                self.applied.insert(k);
                            }
                        }
                        _ => {}
                    }
                }
                kept.push(Item::of(&item, known, stream));
            }
        }
    }
}

/// What the paused run did that some rules are scoped by.
pub struct Context {
    /// Each `suspendAt` address it woke at.
    pub resumed: BTreeSet<String>,
    /// Each join frame it recorded, by its address.
    pub joined: BTreeSet<String>,
}

/// `stream` with each rule across items applied, in the file's order.
fn normalised(stream: &str, view: &View, known: &[&Known], context: &Context, applied: &mut BTreeSet<usize>) -> Vec<Item> {
    let mut items = view.streams.get(stream).cloned().unwrap_or_default();
    let later = |k: &&Known| !k.rule.on_one_item();
    let mut order: Vec<(usize, &&Known)> = known.iter().enumerate().filter(|(_, k)| k.stream == stream && later(k)).collect();
    // Entries are grouped and reordered once every other rule has had its say.
    order.sort_by_key(|(i, k)| (matches!(k.rule, Rule::ByAddress | Rule::AnyOrderWhenJoined | Rule::TotalBySource), *i));
    for (k, entry) in order {
        let before = items.len();
        items = match entry.rule {
            Rule::FirstOfEach => {
                let mut seen = BTreeSet::new();
                items.into_iter().filter(|i| !i.fits.contains(&k) || seen.insert(i.sha.clone())).collect()
            }
            Rule::ReturnOfResumedFrame => items
                .into_iter()
                .filter(|i| !(i.fits.contains(&k) && !i.frame.is_empty() && context.resumed.iter().any(|a| a.starts_with(&format!("{}.", i.frame)))))
                .collect(),
            Rule::AssignOfJoinedStatement => items.into_iter().filter(|i| !(i.fits.contains(&k) && context.joined.contains(&i.address))).collect(),
            Rule::AnyOrderWhenJoined => {
                if !context.joined.is_empty() && !items.is_empty() {
                    applied.insert(k);
                    items.sort_by(|a, b| a.sha.cmp(&b.sha));
                }
                items
            }
            Rule::ByAddress => {
                let in_branch = |address: &str| address.split('.').any(|s| s.starts_with('i') || s.starts_with('b'));
                let (mut rest, mut groups) = (Vec::new(), BTreeMap::<String, Vec<Item>>::new());
                for item in items {
                    if in_branch(&item.address) {
                        groups.entry(item.address.clone()).or_default().push(item);
                    } else {
                        rest.push(item);
                    }
                }
                if !groups.is_empty() {
                    applied.insert(k);
                }
                rest.extend(groups.into_iter().map(|(address, entries)| Item {
                    sha: sha256(&entries.iter().map(|e| e.sha.as_str()).collect::<Vec<_>>().join(",")),
                    preview: format!("{{\"address\":\"{address}\",\"entries\":{},\"first\":{}}}", entries.len(), entries[0].preview),
                    address,
                    frame: String::new(),
                    fits: BTreeSet::new(),
                    amount: None,
                }));
                rest
            }
            Rule::TotalBySource => {
                let (mut rest, mut totals) = (Vec::new(), BTreeMap::<String, (f64, usize)>::new());
                for item in items {
                    match item.amount.clone().filter(|_| item.fits.contains(&k)) {
                        Some((source, microdollars)) => {
                            let total = totals.entry(source).or_default();
                            total.0 += microdollars;
                            total.1 += 1;
                        }
                        None => rest.push(item),
                    }
                }
                if totals.values().any(|(_, n)| *n > 1) {
                    applied.insert(k);
                }
                rest.extend(totals.into_iter().map(|(source, (microdollars, _))| {
                    let text = json!({ "source": source, "microdollars": microdollars, "total": true }).to_string();
                    Item { sha: sha256(&text), preview: text, address: String::new(), frame: String::new(), fits: BTreeSet::new(), amount: None }
                }));
                rest
            }
            Rule::SetRunAside => items,
            Rule::Drop | Rule::DropMember | Rule::PositionByHandle | Rule::DedupeElements => unreachable!("applied to one item as its segment ends"),
        };
        if items.len() < before {
            applied.insert(k);
        }
    }
    items
}

/// Keeps the first of equal elements in each list `steps` names; whether any was removed.
fn dedupe_at(item: &mut Json, steps: &[&str]) -> bool {
    match (steps, item) {
        ([], Json::Array(elements)) => {
            let before = elements.len();
            let mut seen = Vec::new();
            elements.retain(|element| {
                let fresh = !seen.contains(element);
                if fresh {
                    seen.push(element.clone());
                }
                fresh
            });
            elements.len() < before
        }
        ([step, rest @ ..], Json::Object(members)) if *step == "*" => members.values_mut().fold(false, |any, member| dedupe_at(member, rest) | any),
        ([step, rest @ ..], Json::Object(members)) => members.get_mut(*step).is_some_and(|member| dedupe_at(member, rest)),
        _ => false,
    }
}

/// Removes the member at `pointer`, a step `*` standing for every member or
/// element at that step; whether there was one.
fn remove_at(item: &mut Json, pointer: &str) -> bool {
    fn remove(item: &mut Json, steps: &[&str]) -> bool {
        match (steps, item) {
            ([], _) => false,
            ([last], Json::Object(members)) => members.remove(*last).is_some(),
            ([step, rest @ ..], Json::Object(members)) if *step == "*" => members.values_mut().fold(false, |any, member| remove(member, rest) | any),
            ([step, rest @ ..], Json::Array(elements)) if *step == "*" => elements.iter_mut().fold(false, |any, element| remove(element, rest) | any),
            ([step, rest @ ..], Json::Object(members)) => members.get_mut(*step).is_some_and(|member| remove(member, rest)),
            _ => false,
        }
    }
    let steps: Vec<&str> = pointer.split('/').skip(1).collect();
    remove(item, &steps)
}

/// The first place two streams part, as a line a reader can act on.
fn first_difference(stream: &str, a: &[Item], b: &[Item]) -> Option<String> {
    let at = (0..a.len().max(b.len())).find(|&i| a.get(i).map(|x| &x.sha) != b.get(i).map(|x| &x.sha))?;
    let show = |x: Option<&Item>| x.map_or("(none)".to_string(), |x| x.preview.clone());
    Some(format!("{stream}[{at}] of {} / {}: straight {} | paused {}", a.len(), b.len(), show(a.get(at)), show(b.get(at))))
}

/// Where the paused run parts from the straight run, the known differences
/// applied to both: empty when they agree; and the entries (by place) that
/// applied to either run.
pub fn differences(straight: &View, paused: &View, context: &Context, known: &[&Known]) -> (Vec<String>, BTreeSet<usize>) {
    let mut applied: BTreeSet<usize> = straight.applied.union(&paused.applied).copied().collect();
    let set_aside = known.iter().enumerate().find(|(k, entry)| {
        entry.rule == Rule::SetRunAside && paused.streams.get(entry.stream.as_str()).is_some_and(|items| items.iter().any(|item| item.fits.contains(k)))
    });
    if let Some((k, _)) = set_aside {
        applied.insert(k);
        return (Vec::new(), applied);
    }
    let found = STREAMS
        .iter()
        .filter_map(|stream| {
            let a = normalised(stream, straight, known, context, &mut applied);
            let b = normalised(stream, paused, known, context, &mut applied);
            first_difference(stream, &a, &b)
        })
        .collect();
    (found, applied)
}
