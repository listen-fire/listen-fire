//! Real current-spelling movements run end to end through the typed interface, host family
//! by host family, each compared with the same run through the JSON boundary
//! (crate::begin, answered with the wire a TypeScript or listen-fire host writes by
//! hand), so the typed mapping is held to the JSON route's behaviour rather
//! than to itself.

use std::collections::VecDeque;

use serde_json::{Value as Json, json};

use super::test_time::{Time, block_on};
use super::*;
use crate::executor::{Answer, PendingRequest, Step};

/// One adapter, `world`, with everything the families below need: a monster
/// the event is about, notes that are written under a fuzzy identity, a
/// document holding a file, and tickets whose `Reply` edge is listenable
/// (as are a monster's taunts, a note's comments and a reply's reactions).
const CATALOG: &str = r#"{
  "adapters": { "world": { "constructionArgs": [], "canFire": true, "schemas": { "": {
    "positions": {
      "Monster": { "properties": { "Name": "text", "Slayer": "text", "Scroll": "file" }, "edges": { "Lair": { "target": "Note" }, "Taunts": { "target": "Reply", "listenable": true, "sequenced": "chronological" } } },
      "Note": { "properties": { "Title": "text", "Attachment": "file" }, "edges": { "Comments": { "target": "Reply", "listenable": true, "sequenced": "chronological" } } },
      "Ticket": { "properties": { "Subject": "text" }, "edges": { "Reply": { "target": "Reply", "listenable": true, "sequenced": "chronological" } } },
      "Reply": { "properties": { "Body": "text" }, "edges": { "Reactions": { "target": "Reply", "listenable": true, "sequenced": "chronological" } } }
    },
    "collections": { "notes": { "target": "Note" }, "tickets": { "target": "Ticket" }, "Monster": { "target": "Monster", "readable": false, "listenable": true, "delivery": "connection" } },
    "supportsInPlaceUpdate": true,
    "writableRoots": {
      "Note": { "fields": { "Title": "text", "Attachment": "file" }, "resultShape": { "externalId": "text", "Title": "text" }, "fuzzyResolution": true },
      "Ticket": { "fields": { "Subject": "text" }, "resultShape": { "externalId": "text" } },
      "Monster": { "fields": { "Slayer": "text" }, "resultShape": { "externalId": "text" } },
      "Reply": { "fields": { "Body": "text" }, "resultShape": { "externalId": "text" } }
    }
  } } } },
  "credentials": {},
  "plugins": {
    "lookup": { "args": ["q"], "requiredArgs": ["q"], "priced": false, "output": { "kind": "value", "type": "text" } },
    "weigh": { "args": ["q"], "requiredArgs": ["q"], "argTypes": { "q": "text" }, "priced": false, "output": { "kind": "value", "type": "number" } },
    "tags": { "args": ["q"], "requiredArgs": ["q"], "argTypes": { "q": "text" }, "priced": false, "output": { "kind": "value", "type": { "kind": "list", "of": "text" } } },
    "@guild/roll/isSlayer": { "args": ["q"], "requiredArgs": ["q"], "argTypes": { "q": "text" }, "priced": false, "output": { "kind": "value", "type": "boolean" }, "package": "@guild/roll", "name": "isSlayer", "pure": true },
    "@guild/roll/isSlayerOf": { "args": ["q", "guild"], "requiredArgs": ["q"], "argTypes": { "q": "text", "guild": "text" }, "priced": false, "output": { "kind": "value", "type": "boolean" }, "package": "@guild/roll", "name": "isSlayerOf", "pure": true },
    "@guild/roll/slayerNamed": { "args": ["q"], "requiredArgs": ["q"], "argTypes": { "q": "text" }, "priced": false, "output": { "kind": "record", "fields": { "Name": "text", "Rank": { "kind": "enum", "options": ["novice", "master"] } }, "maybeAbsent": true }, "package": "@guild/roll", "name": "slayerNamed", "pure": true },
    "@guild/roll/guestNamed": { "args": ["q"], "requiredArgs": ["q"], "argTypes": { "q": "text" }, "priced": false, "output": { "kind": "record", "fields": { "Nickname": { "kind": "maybeAbsent", "of": "text" } }, "maybeAbsent": true }, "package": "@guild/roll", "name": "guestNamed", "pure": true }
  },
  "models": ["claude-haiku-4-5", "claude-sonnet-4-5", "claude-opus-4-5"]
}"#;

const NOW: &str = "2026-03-12T12:00:00.000Z";

fn input(source: &str) -> RunInput {
    let event = Event::new("world", Data::map([("Name", Data::text("Dragon")), ("Slayer", Data::text("Ada"))]))
        .of_type("monster.slain")
        .about("Monster", "m1");
    RunInput::new(source, event, NOW).function("m").catalog(Catalog::from_json(CATALOG).unwrap())
}

/// The movement's source with `body` as its one function.
fn movement(imports: &str, body: &str) -> String {
    format!("import {{ world }} from adapters\n{imports}game = connect world\nfunction m(monster: <game-[:Monster]->>) {{\n{body}}}\nlisten to game-[:Monster]-> fire m\n")
}

fn errors(source: &str) -> Vec<Problem> {
    check(source, &Catalog::from_json(CATALOG).unwrap(), LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect()
}

fn finished(outcome: Result<Outcome, EmbedError>) -> RunResult {
    match outcome.unwrap() {
        Outcome::Finished(ran) => ran,
        other => panic!("not finished: {other:?}"),
    }
}

// ── the world adapter, typed ──

/// The world as a typed host: every call it answers is also recorded.
#[derive(Default)]
struct World {
    calls: Vec<(String, Data)>,
    notes: Vec<(String, String)>,
    /// Replies on each ticket (by id, or `*` on every one) the listing
    /// holds, oldest first.
    replies: Vec<(String, String)>,
    /// Records gone from the world: `awaitKeys` answers `gone` for them.
    gone: Vec<String>,
    /// Fields that read otherwise now than the record held them (a record
    /// changed since the run read it).
    fields_now: Vec<(String, String)>,
    /// Existing notes `resolveEntity` offers as candidates.
    candidates: Vec<(String, String)>,
    updated: Vec<(String, String)>,
    /// The notes in the monster's lair, by id; none: `note-lair` alone.
    lair: Vec<String>,
    /// Titles whose creation the world refuses.
    refused: Vec<String>,
    /// Titles whose creation the world refuses as `LegalHold`, a kind a
    /// note declares in `handler_resume`'s catalog.
    held: Vec<String>,
    /// The notes with a comment on them, by id.
    commented: Vec<String>,
}

impl World {
    fn record(id: &str, record_type: &str, fields: Data) -> Data {
        Data::map([("adapterType", Data::text("world")), ("externalId", Data::text(id)), ("recordType", Data::text(record_type)), ("data", fields)])
    }
}

impl Adapters for World {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        assert_eq!(request.adapter_type, "world");
        ready(Ok(AdapterInstance {
            id: "w".into(),
            methods: ["createRecord", "updateRecord", "resolveEntity", "getFieldValue", "getRelated", "awaitKeys", "describe", "linkRecords"].map(String::from).to_vec(),
        }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        ready(Ok(match call.method.as_str() {
            "linkRecords" => AdapterReply::ok(Data::map([("created", Data::Bool(true))])),
            "getFieldValue" if call.args.get("fieldId").and_then(Data::as_text) == Some("Scroll") => AdapterReply::ok(Data::File(FileRef::made(
                1,
                FileDescriptor { name: Some("scroll.txt".into()), content_type: Some("text/plain".into()), size: Some(12.0), handle: Some("blob-1".into()) },
            ))),
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                if let Some((_, value)) = self.fields_now.iter().find(|(f, _)| *f == field) {
                    return ready(Ok(AdapterReply::ok(Data::text(value))));
                }
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            // A ticket's replies so far, oldest first.
            "getRelated" if call.args.get("fieldId").and_then(Data::as_text) == Some("Reply") => {
                let ticket = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("recordId")).and_then(Data::as_text).unwrap_or_default().to_string();
                AdapterReply::ok(Data::List(
                    self.replies
                        .iter()
                        .filter(|(on, _)| *on == ticket || on == "*")
                        .enumerate()
                        .map(|(i, (_, body))| {
                            Data::map([(
                                "position",
                                Data::map([
                                    ("recordType", Data::text("Reply")),
                                    ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(format!("reply-{i}"))), ("data", Data::map([("Body", Data::text(body))]))])),
                                ]),
                            )])
                        })
                        .collect(),
                ))
            }
            // A ticket's replies wait under its id.
            "awaitKeys" => {
                let heads = match call.args.get("heads") {
                    Some(Data::List(heads)) => heads.clone(),
                    _ => Vec::new(),
                };
                AdapterReply::ok(Data::List(
                    heads
                        .iter()
                        .map(|head| {
                            let id = head.get("recordId").and_then(Data::as_text).unwrap_or_default().to_string();
                            if self.gone.iter().any(|gone| *gone == id || gone == "*") { Data::map([("gone", Data::Bool(true))]) } else { Data::map([("key", Data::text(format!("ticket:{id}")))]) }
                        })
                        .collect(),
                ))
            }
            "describe" => AdapterReply::ok(Data::Null),
            // A note's comments: one, on each note commented on.
            "getRelated" if call.args.get("fieldId").and_then(Data::as_text) == Some("Comments") => {
                let note = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("recordId")).and_then(Data::as_text).unwrap_or_default().to_string();
                let comments = self.commented.iter().filter(|commented| **commented == note).map(|_| {
                    Data::map([(
                        "position",
                        Data::map([
                            ("recordType", Data::text("Reply")),
                            ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(format!("comment-on-{note}"))), ("data", Data::map([("Body", Data::text("hi"))]))])),
                        ]),
                    )])
                });
                AdapterReply::ok(Data::List(comments.collect()))
            }
            // The monster's lair: its notes, their fields on the landing.
            "getRelated" => {
                let lair = if self.lair.is_empty() { vec!["note-lair".to_string()] } else { self.lair.clone() };
                AdapterReply::ok(Data::List(
                    lair.iter()
                        .map(|id| {
                            Data::map([(
                                "position",
                                Data::map([
                                    ("recordType", Data::text("Note")),
                                    ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(id)), ("data", Data::map([("Title", Data::text("Cave"))]))])),
                                ]),
                            )])
                        })
                        .collect(),
                ))
            }
            "createRecord" => {
                let record_type = call.args.get("recordType").and_then(Data::as_text).unwrap_or_default().to_string();
                let fields = call.args.get("fields").cloned().unwrap_or(Data::Null);
                if fields.get("Title").and_then(Data::as_text).is_some_and(|title| self.refused.iter().any(|refused| refused == title)) {
                    return ready(Ok(AdapterReply::error("adapter_error", "the world refuses this note")));
                }
                if fields.get("Title").and_then(Data::as_text).is_some_and(|title| self.held.iter().any(|held| held == title)) {
                    let fields = serde_json::Map::from_iter([("Rule".to_string(), json!("R-12"))]);
                    return ready(Ok(AdapterReply::refused(WriteRefusal { kind: "LegalHold".into(), message: "Held for case C-7".into(), fields })));
                }
                let id = format!("{}-{}", record_type.to_lowercase(), self.calls.len());
                if record_type == "Note" {
                    self.notes.push((id.clone(), fields.get("Title").and_then(Data::as_text).unwrap_or_default().to_string()));
                }
                AdapterReply::ok(World::record(&id, &record_type, fields))
            }
            "updateRecord" => {
                let id = call.args.get("externalId").and_then(Data::as_text).unwrap_or_default().to_string();
                let record_type = call.args.get("recordType").and_then(Data::as_text).unwrap_or("Note").to_string();
                let fields = call.args.get("fields").cloned().unwrap_or(Data::Null);
                self.updated.push((id.clone(), fields.get("Title").and_then(Data::as_text).unwrap_or_default().to_string()));
                AdapterReply::ok(World::record(&id, &record_type, fields))
            }
            "resolveEntity" => AdapterReply::ok(Data::map([(
                "candidates",
                Data::List(self.candidates.iter().map(|(id, title)| World::record(id, "Note", Data::map([("Title", Data::text(title))]))).collect()),
            )])),
            other => AdapterReply::error("adapter_error", format!("the world does not answer {other}")),
        }))
    }
}

// ── the JSON route ──

fn o(entries: Vec<(&str, Json)>) -> Json {
    json!(["o", entries.into_iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()])
}

fn l(items: Vec<Json>) -> Json {
    json!(["l", items])
}

fn wire_cost(source: &str, microdollars: f64) -> Json {
    l(vec![o(vec![("source", json!(source)), ("microdollars", json!(microdollars))])])
}

type Scripted<'a> = Box<dyn FnMut(&str, &Json) -> Option<Json> + 'a>;

/// The JSON boundary: the segment input the typed route builds, driven by a
/// host that answers each request in the wire's own words.
struct Wire<'a> {
    seen: Vec<(String, Json)>,
    answer: Scripted<'a>,
}

impl<'a> Wire<'a> {
    /// `answer` serves what the test scripts; the world and the plain
    /// families (locks, clock, ids…) are served by `wire_world` after it.
    fn new(mut world: WireWorld, mut answer: impl FnMut(&str, &Json) -> Option<Json> + 'a) -> Wire<'a> {
        Wire { seen: Vec::new(), answer: Box::new(move |label, args| answer(label, args).or_else(|| world.answer(label, args))) }
    }

    /// The outcome of running `input` through the JSON boundary, its segment
    /// entered as `entry` says.
    fn drive(&mut self, input: &RunInput, entry: Entry<'_>, served: &mut Hosts<'_>) -> Outcome {
        self.drive_serving(input, entry, &served.serves())
    }

    /// `drive`, for a host that serves the optional methods `serves`.
    fn drive_serving(&mut self, input: &RunInput, entry: Entry<'_>, serves: &[&str]) -> Outcome {
        let credential_ids = input.catalog.snapshot.credential_names().into_iter().map(|name| (name.to_string(), json!(name))).collect();
        let mut segment = crate::begin(&input_text(serves, input, &entry, credential_ids, "segment")).unwrap();
        let mut queue = VecDeque::new();
        let mut step = segment.start().unwrap();
        let done = loop {
            crate::assert_written_as_through_value(&step);
            match step {
                Step::Done(done) => break done,
                Step::Pending(pending) => {
                    queue.extend(pending);
                    let request: PendingRequest = queue.pop_front().unwrap();
                    let label = format!("{}.{}", request.family, request.method);
                    self.seen.push((label.clone(), request.args.clone()));
                    let answer: Answer = Ok((self.answer)(&label, &request.args));
                    step = segment.answer(request.id, answer).unwrap();
                }
            }
        };
        outcome(&done, &[])
    }

    fn args_of(&self, label: &str) -> Vec<&Json> {
        self.seen.iter().filter(|(seen, _)| seen == label).map(|(_, args)| args).collect()
    }
}

/// The world, answered as a JSON host answers it.
#[derive(Default)]
struct WireWorld {
    candidates: Vec<(String, String)>,
    calls: usize,
    ids: usize,
    /// The positions a call registered, which later calls name by handle.
    positions: std::collections::BTreeMap<u64, Data>,
}

impl WireWorld {
    fn record(id: &str, record_type: &str, fields: Json) -> Json {
        o(vec![("adapterType", json!("world")), ("externalId", json!(id)), ("recordType", json!(record_type)), ("data", fields)])
    }

    fn answer(&mut self, label: &str, args: &Json) -> Option<Json> {
        match label {
            "adapters.resolve" => Some(json!({ "instance": "w", "methods": ["createRecord", "updateRecord", "resolveEntity", "getFieldValue", "getRelated", "awaitKeys", "describe"] })),
            "adapters.call" => {
                self.calls += 1;
                let mut call = Data::from_wire(&args["args"]).unwrap();
                if let Some(handle) = args.get("positionRef").and_then(Json::as_u64) {
                    if let Some(position) = args.get("position") {
                        self.positions.insert(handle, Data::from_wire(position).unwrap());
                    }
                    let rest = match call {
                        Data::Map(entries) => entries,
                        _ => Vec::new(),
                    };
                    call = Data::Map(std::iter::once(("position".to_string(), self.positions[&handle].clone())).chain(rest).collect());
                }
                let method = args["method"].as_str().unwrap();
                let result = match method {
                    "getFieldValue" => {
                        let field = call.get("fieldId").and_then(Data::as_text).unwrap_or_default();
                        if field == "Scroll" {
                            json!(["F", 1, { "name": "scroll.txt", "contentType": "text/plain", "size": 12.0, "handle": "blob-1" }])
                        } else {
                            let position = call.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                            position.and_then(|d| d.get(field).cloned()).unwrap_or(Data::Null).to_wire()
                        }
                    }
                    "describe" => Json::Null,
                    "createRecord" => {
                        let record_type = call.get("recordType").and_then(Data::as_text).unwrap_or_default().to_string();
                        let fields = call.get("fields").cloned().unwrap_or(Data::Null).to_wire();
                        Self::record(&format!("{}-{}", record_type.to_lowercase(), self.calls), &record_type, fields)
                    }
                    "updateRecord" => {
                        let id = call.get("externalId").and_then(Data::as_text).unwrap_or_default().to_string();
                        let fields = call.get("fields").cloned().unwrap_or(Data::Null).to_wire();
                        Self::record(&id, "Note", fields)
                    }
                    "resolveEntity" => o(vec![(
                        "candidates",
                        l(self.candidates.iter().map(|(id, title)| Self::record(id, "Note", o(vec![("Title", json!(title))]))).collect()),
                    )]),
                    "getRelated" => l(vec![]),
                    "awaitKeys" => {
                        let heads = match call.get("heads") {
                            Some(Data::List(heads)) => heads.clone(),
                            _ => Vec::new(),
                        };
                        l(heads.iter().map(|head| o(vec![("key", json!(format!("ticket:{}", head.get("recordId").and_then(Data::as_text).unwrap_or_default())))])).collect())
                    }
                    other => return Some(json!({ "error": { "kind": "adapter_error", "message": format!("the world does not answer {other}") } })),
                };
                Some(json!({ "result": result }))
            }
            "locks.acquire" => Some(json!({ "token": args["names"].as_array().unwrap().iter().filter_map(Json::as_str).collect::<Vec<_>>().join(",") })),
            "control.cancel.cancelled" | "control.cancel.cancelledNow" => Some(json!(false)),
            "clock.now" => Some(json!({ "nowIso": NOW })),
            "ids.mint" => {
                let count = args["count"].as_u64().unwrap();
                Some(json!((0..count).map(|_| { self.ids += 1; format!("id-{}", self.ids) }).collect::<Vec<_>>()))
            }
            _ => None,
        }
    }
}

// ── the stores ──

/// Parks, joins and waits in memory.
#[derive(Default)]
pub(super) struct Parks {
    pub(super) timers: Vec<TimerPark>,
    joins: Vec<(String, i64)>,
    exports: Vec<(String, BranchExport)>,
    /// Library texts a park names by hash, the hash being the index.
    sources: Vec<String>,
    /// The arrival log, its seq the index plus one.
    log: Vec<Logged>,
    waits: Vec<Wait>,
    wait_parks: Vec<WaitPark>,
    wait_wakes: Vec<String>,
    /// Replies `(identity, body)` that land on the next record a wait opens
    /// on, as the wait opens: after the mark, before anything reads them.
    landing_as_it_opens: Vec<(String, String)>,
    /// How many times a wait was asked to open, a wait already open included.
    opened: usize,
}

/// One arrival on a record's edge.
struct Logged {
    edge: String,
    key: String,
    identity: String,
    landing: Data,
    gone: bool,
}

/// A wait, and what it has noted: (identity, matched). `key` None: opened
/// on a record already gone.
struct Wait {
    id: String,
    edge: String,
    key: Option<String>,
    since: i64,
    noted: Vec<(String, bool)>,
}

impl Wait {
    /// The key of a wait opened on a record that was there.
    fn key(&self) -> &str {
        self.key.as_deref().unwrap_or_else(|| panic!("wait {} opened on a record already gone", self.id))
    }
}

impl Parks {
    /// An arrival on the record `key` names: a reply.
    fn reply_arrives(&mut self, key: &str, identity: &str, body: &str) {
        self.arrives("Reply", key, identity, body);
    }

    /// An arrival on `edge` of the record `key` names: a reply, its record
    /// id its identity.
    fn arrives(&mut self, edge: &str, key: &str, identity: &str, body: &str) {
        let landing = Data::map([("recordId", Data::text(identity)), ("recordType", Data::text("Reply")), ("fields", Data::map([("Body", Data::text(body))]))]);
        self.log.push(Logged { edge: edge.into(), key: key.into(), identity: identity.into(), landing, gone: false });
    }

    /// The wait open on `edge`, as `(id, key)`.
    fn wait_on(&self, edge: &str) -> (String, String) {
        let wait = self.waits.iter().find(|w| w.edge == edge).unwrap_or_else(|| panic!("no wait on {edge}: {:?}", self.waits.iter().map(|w| (&w.edge, &w.key)).collect::<Vec<_>>()));
        (wait.id.clone(), wait.key().to_string())
    }

    fn the_wait(&self, wait_id: &str) -> HostResult<&Wait> {
        self.waits.iter().find(|w| w.id == wait_id).ok_or_else(|| HostFailure::new(format!("no wait {wait_id}")))
    }
}

impl Store for Parks {
    fn keeps_parks(&self) -> bool {
        true
    }
    fn commit_timer_park(&mut self, park: TimerPark) -> HostFuture<()> {
        self.timers.push(park);
        ready(Ok(()))
    }
    fn record_join(&mut self, frame: &str, parked_children: i64) -> HostFuture<()> {
        // A frame parked again (an op whose resume parks more members) is
        // recorded afresh, as a store keeps one row per frame.
        match self.joins.iter_mut().find(|(f, _)| f == frame) {
            Some(join) => join.1 = parked_children,
            None => self.joins.push((frame.into(), parked_children)),
        }
        ready(Ok(()))
    }
    fn decrement_join(&mut self, frame: &str, _branch: &str, _leaf: &str) -> HostFuture<bool> {
        ready(match self.joins.iter_mut().find(|(f, _)| f == frame) {
            Some(join) => {
                join.1 -= 1;
                Ok(join.1 == 0)
            }
            None => Err("no such join".into()),
        })
    }
    fn persist_branch_export(&mut self, frame: &str, export: BranchExport) -> HostFuture<()> {
        self.exports.push((frame.into(), export));
        ready(Ok(()))
    }
    fn collect_branch_exports(&mut self, frame: &str) -> HostFuture<Vec<BranchExport>> {
        ready(Ok(self.exports.iter().filter(|(f, _)| f == frame).map(|(_, e)| e.clone()).collect()))
    }
    fn cancel_subtrees(&mut self, prefixes: &[String], exclude: Option<&str>) -> HostFuture<()> {
        self.wait_parks.retain(|a| Some(a.address.as_str()) == exclude || !prefixes.iter().any(|p| a.address.starts_with(p.as_str())));
        ready(Ok(()))
    }
    fn wait_mark(&mut self) -> HostFuture<i64> {
        ready(Ok(self.log.len() as i64))
    }
    fn open_wait(&mut self, wait: OpenWait) -> HostFuture<String> {
        assert_eq!(wait.adapter_type, "world");
        self.opened += 1;
        if let Some(open) = self.waits.iter().find(|w| w.edge == wait.edge && w.key.is_some() && w.key == wait.key) {
            return ready(Ok(open.id.clone()));
        }
        let id = format!("w{}", self.waits.len() + 1);
        if let Some(key) = &wait.key {
            for (identity, body) in std::mem::take(&mut self.landing_as_it_opens) {
                self.arrives(&wait.edge, key, &identity, &body);
            }
        }
        self.waits.push(Wait { id: id.clone(), edge: wait.edge, key: wait.key, since: wait.since, noted: Vec::new() });
        ready(Ok(id))
    }
    fn wait_arrivals(&mut self, wait_id: &str) -> HostFuture<WaitArrivals> {
        ready(self.the_wait(wait_id).map(|wait| {
            let after = self.log.iter().enumerate().skip(wait.since as usize).filter(|(_, a)| a.edge == wait.edge && wait.key.as_deref() == Some(a.key.as_str()));
            let mut read = WaitArrivals::default();
            for (index, arrival) in after {
                if !arrival.gone && !wait.noted.iter().any(|(identity, _)| *identity == arrival.identity) && !read.arrivals.iter().any(|a| a.identity == arrival.identity) {
                    read.arrivals.push(LoggedArrival { seq: index as i64 + 1, identity: arrival.identity.clone(), version: None, landing: arrival.landing.clone() });
                }
            }
            read
        }))
    }
    fn note_arrival(&mut self, wait_id: &str, identity: &str, _version: Option<&str>, matched: bool) -> HostFuture<bool> {
        let Some(wait) = self.waits.iter_mut().find(|w| w.id == wait_id) else { return ready(Err(HostFailure::new(format!("no wait {wait_id}")))) };
        if wait.noted.iter().any(|(noted, _)| noted == identity) {
            return ready(Ok(false));
        }
        wait.noted.push((identity.into(), matched));
        ready(Ok(matched))
    }
    fn commit_wait_park(&mut self, park: WaitPark) -> HostFuture<()> {
        self.wait_parks.push(park);
        ready(Ok(()))
    }
    fn wake_wait(&mut self, wait_id: &str) -> HostFuture<()> {
        self.wait_wakes.push(wait_id.into());
        ready(Ok(()))
    }
    fn save_source(&mut self, source: &str) -> HostFuture<String> {
        self.sources.push(source.to_string());
        ready(Ok((self.sources.len() - 1).to_string()))
    }
    fn load_source(&mut self, hash: &str) -> HostFuture<Option<String>> {
        ready(Ok(hash.parse::<usize>().ok().and_then(|i| self.sources.get(i).cloned())))
    }
}

// ── the families ──

/// A model that answers each call with `reply` and charges for it.
struct Model {
    reply: Data,
    calls: Vec<ModelCall>,
}

impl Models for Model {
    fn call(&mut self, call: ModelCall) -> HostFuture<ModelReply> {
        self.calls.push(call);
        ready(Ok(ModelReply { parsed_json: self.reply.clone(), raw_text: None, cost: vec![Cost { source: "model:test".into(), microdollars: 7.0 }] }))
    }
}

fn titles(world: &World) -> Vec<&str> {
    world.notes.iter().map(|(_, title)| title.as_str()).collect()
}

/// A shape whose one described text field drafts a line from the data
/// handed in: what an author writes where 0.16 wrote `ai("…")`.
const REPLY: &str = "node Reply: \"a reply to this monster's slayer\" {\n  Line: <text> \"one line that thanks the slayer by name\"\n}\n";

/// A line of prose drafted by extraction: the node's and the field's words
/// reach the model's request beside the content, and the field's value is
/// what the run writes.
#[test]
fn a_line_drafted_through_a_described_field_reaches_the_model_and_is_written() {
    let source = movement(REPLY, "  line = extractOne([monster.Name, monster.Slayer], Reply)?.Line\n  write game-[:notes]-> { Title ?: line }\n");
    assert_eq!(errors(&source), vec![]);
    let reply = json!({ "record": { "Line": { "value": "Thank you, Ada.", "evidence": { "item": 1, "quote": "Ada" } } } });
    let (mut world, mut model) = (World::default(), Model { reply: Data::from(reply), calls: Vec::new() });
    finished(block_on(run(&mut Hosts::new().adapters(&mut world).models(&mut model), &input(&source))));
    assert_eq!(titles(&world), vec!["Thank you, Ada."]);
    assert_eq!(model.calls.len(), 1);
    assert_eq!(model.calls[0].label, "movement_extract_call");
    let blocks = &model.calls[0].blocks;
    let asked = serde_json::to_string(blocks).unwrap();
    for words in ["Dragon", "Ada", "a reply to this monster's slayer", "one line that thanks the slayer by name"] {
        assert!(asked.contains(words), "{words} in {asked}");
    }
}

/// The monster a listen hands its function is linked to the note a walk
/// found, along a `Lair` the world lets a program write: both records the
/// run read, each sent by its id and its type.
#[test]
fn the_listens_record_is_linked_to_a_record_a_walk_found() {
    let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
    catalog["adapters"]["world"]["schemas"][""]["positions"]["Monster"]["edges"]["Lair"]["writable"] = json!(true);
    let catalog = Catalog::from_json(&catalog.to_string()).unwrap();
    let source = movement("", "  game-[n:notes]-> {\n    link monster -[:Lair]-> n\n  }\n");
    let refused: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(refused, vec![]);
    let mut world = World::default();
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world), &input(&source).catalog(catalog))));
    let linked: Vec<&Data> = world.calls.iter().filter(|(method, _)| method == "linkRecords").map(|(_, args)| args).collect();
    assert_eq!(linked.len(), 1, "{:?}", world.calls);
    let end = |side: &str, field: &str| linked[0].get(side).and_then(|end| end.get(field)).and_then(Data::as_text).map(str::to_string);
    assert_eq!((end("from", "recordType"), end("from", "externalId")), (Some("Monster".into()), Some("m1".into())));
    assert_eq!((end("to", "recordType"), end("to", "externalId")), (Some("Note".into()), Some("note-lair".into())));
    assert_eq!(ran.writes.last().and_then(|row| row.get("kind")).and_then(Data::as_text), Some("link"), "{:?}", ran.writes);
}

/// The world with deals whose `Stage` is a choice of "Won" or "Lost", and
/// bases that lead to them.
fn staged_catalog() -> Catalog {
    let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
    let schema = &mut catalog["adapters"]["world"]["schemas"][""];
    schema["positions"]["Deal"] = json!({ "properties": { "Name": "text", "Stage": { "kind": "enum", "options": ["Won", "Lost"] } }, "edges": {}, "displayName": "Deals" });
    schema["positions"]["Base"] = json!({ "properties": { "Name": "text" }, "edges": { "Deals": { "target": "Deal" } } });
    schema["collections"]["Bases"] = json!({ "target": "Base" });
    schema["collections"]["Deals"] = json!({ "target": "Deal" });
    Catalog::from_json(&catalog.to_string()).unwrap()
}

/// A movement over the staged world: its types, then `declared`, then `body`
/// as its one function's.
fn staged(declared: &str, body: &str) -> String {
    format!(
        "import {{ world }} from adapters\ngame = connect world\n\
         type Kind = <\"A\" | \"B\">\n\
         type S = <game-[:Deals]->.Stage>\n\
         type A = <game-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->.Stage>\n\
         {declared}function m(monster: <game-[:Monster]->>) {{\n{body}}}\nlisten to game-[:Monster]-> fire m\n"
    )
}

fn staged_titles(source: &str, model: &mut Model) -> (Vec<String>, String) {
    let catalog = staged_catalog();
    let refused: Vec<Problem> = check(source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(refused, vec![], "{source}");
    let mut world = World::default();
    let event = Event::new("world", Data::map([("Name", Data::text("Dragon")), ("Slayer", Data::text("Ada"))])).of_type("monster.slain").about("Monster", "m1");
    let input = RunInput::new(source, event, NOW).function("m").catalog(catalog);
    let outcome = block_on(run(&mut Hosts::new().adapters(&mut world).models(model), &input));
    (titles(&world).into_iter().map(str::to_string).collect(), format!("{outcome:?}"))
}

/// A node's field typed by a `type` whose type is a borrowed field is the
/// choice the check typed it as at run too: the model is offered the
/// choices, and a reply outside them is taken as no value, whether the
/// `type` borrows through one hop or names its record by a walk.
#[test]
fn an_extraction_offers_and_holds_the_choice_the_check_typed_a_field_by_an_alias_as() {
    for alias in ["S", "A"] {
        let source = staged(&format!("node Found {{\n  Stage: <{alias}>\n}}\n"), "  stage = extractOne([monster.Name], Found)?.Stage\n  write game-[:notes]-> { Title ?: stage }\n");
        for (replied, written) in [("Won", "Won"), ("Pending", "")] {
            let written = vec![written.to_string()];
            let reply = json!({ "record": { "Stage": { "value": replied, "evidence": { "item": 0, "quote": "Dragon" } } } });
            let mut model = Model { reply: Data::from(reply), calls: Vec::new() };
            let (titles, outcome) = staged_titles(&source, &mut model);
            assert_eq!(titles, written, "<{alias}>, the model replying {replied}: {outcome}");
            let asked = format!("{} {}", model.calls[0].system, serde_json::to_string(&model.calls[0].blocks).unwrap());
            assert!(asked.contains("Won") && asked.contains("Lost"), "<{alias}>: the choices are offered: {asked}");
        }
    }
}

/// The staged world where a deal's `Value` holds a `money`, its `Values` a
/// list of them, and its `Price` a `price` that holds a `money` in turn; a
/// note takes each, as the deal holds it.
fn valued_catalog() -> Catalog {
    let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
    let schema = &mut catalog["adapters"]["world"]["schemas"][""];
    let money = json!({ "kind": "record", "position": { "kind": "position", "position": "money" } });
    let held = [
        ("Value", money.clone()),
        ("Values", json!({ "kind": "list", "of": money })),
        ("Price", json!({ "kind": "record", "position": { "kind": "position", "position": "price" } })),
        ("Tagged", json!({ "kind": "record", "position": { "kind": "position", "position": "tagged" } })),
    ];
    schema["positions"]["tagged"] = json!({ "properties": { "amount": "number", "note": { "kind": "maybeAbsent", "of": "text" } }, "edges": {} });
    schema["positions"]["money"] = json!({ "properties": { "amount": "number", "currency": { "kind": "enum", "options": ["EUR", "USD"] } }, "edges": {} });
    schema["positions"]["price"] = json!({ "properties": { "net": money, "label": "text" }, "edges": {} });
    schema["positions"]["Deal"] = json!({ "properties": { "Name": "text" }, "edges": {} });
    schema["collections"]["Deals"] = json!({ "target": "Deal" });
    for (field, type_) in held {
        schema["positions"]["Deal"]["properties"][field] = type_.clone();
        schema["positions"]["Note"]["properties"][field] = type_.clone();
        schema["writableRoots"]["Note"]["fields"][field] = type_;
    }
    Catalog::from_json(&catalog.to_string()).unwrap()
}

/// A run of a node whose one field borrows the deal's `field`, the model
/// replying `replied` for it each time it is asked: what each call asked,
/// the `field` the note was written with (none: no note), and the outcome.
fn valued_run(field: &str, replied: Json) -> (Vec<String>, Option<Data>, String) {
    let source = format!(
        "import {{ world }} from adapters\ngame = connect world\nnode Found: \"a deal's value\" {{\n  {field}: <game-[:Deals]->.{field}> \"its value\"\n}}\n\
         function m(monster: <game-[:Monster]->>) {{\n  v = extractOne([monster.Name], Found)?.{field}\n  write game-[:notes]-> {{ Title: \"valued\", {field} ?: v }}\n}}\n\
         listen to game-[:Monster]-> fire m\n"
    );
    let catalog = valued_catalog();
    let refused: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(refused, vec![], "{source}");
    let reply = json!({ "record": { field: { "value": replied, "evidence": { "item": 0, "quote": "Dragon" } } } });
    let mut model = Model { reply: Data::from(reply), calls: Vec::new() };
    let mut world = World::default();
    let event = Event::new("world", Data::map([("Name", Data::text("Dragon")), ("Slayer", Data::text("Ada"))])).of_type("monster.slain").about("Monster", "m1");
    let input = RunInput::new(&source, event, NOW).function("m").catalog(catalog);
    let outcome = block_on(run(&mut Hosts::new().adapters(&mut world).models(&mut model), &input));
    let asked = model.calls.iter().map(|call| format!("{} {}", call.system, serde_json::to_string(&call.blocks).unwrap())).collect();
    let written = world.calls.iter().find(|(method, _)| method == "createRecord").map(|(_, args)| args.get("fields").and_then(|f| f.get(field)).cloned().unwrap_or(Data::Null));
    (asked, written, format!("{outcome:?}"))
}

/// What a run says of a reply its shape does not describe, after one retry.
const MISFIT_TWICE: &str = "was answered with something its shape does not describe, twice";

/// An extracted field that holds a record is held to the record's members,
/// as a number is held to being a number: a text or a record of other
/// members is asked again and then fails the run, never written; a money is
/// written as it was answered.
#[test]
fn an_extracted_record_field_is_held_to_its_members() {
    for wrong in [json!("5 EUR"), json!({ "value": 5 }), json!({ "amount": "5", "currency": "EUR" })] {
        let (asked, written, outcome) = valued_run("Value", wrong.clone());
        assert_eq!(written, None, "{wrong} is not a money: {outcome}");
        assert_eq!(asked.len(), 2, "{wrong} is asked again once: {outcome}");
        assert!(outcome.contains(MISFIT_TWICE), "{wrong}: {outcome}");
    }
    let money = json!({ "amount": 5, "currency": "EUR" });
    let (asked, written, outcome) = valued_run("Value", money.clone());
    assert_eq!(written, Some(Data::from(money)), "{outcome}");
    assert_eq!(asked.len(), 1, "{outcome}");
}

/// A member of a record is held as the check types it: required unless the
/// type marks it may be absent, and a choice member is one of its choices. A
/// reply that leaves a required member out, gives it no value, or gives a
/// choice member something else is asked again and then fails the run, never
/// written; a member the type marks may be absent is accepted left out.
#[test]
fn a_record_s_required_member_is_held_as_the_check_types_it() {
    for wrong in [json!({ "amount": 5 }), json!({ "amount": 5, "currency": "GBP" }), json!({ "amount": null, "currency": "EUR" })] {
        let (asked, written, outcome) = valued_run("Value", wrong.clone());
        assert_eq!(written, None, "{wrong} is not a money: {outcome}");
        assert_eq!(asked.len(), 2, "{wrong} is asked again once: {outcome}");
        assert!(outcome.contains(MISFIT_TWICE), "{wrong}: {outcome}");
    }
    let tagged = json!({ "amount": 5 });
    let (asked, written, outcome) = valued_run("Tagged", tagged.clone());
    assert_eq!(written, Some(Data::from(tagged)), "{outcome}");
    assert_eq!(asked.len(), 1, "{outcome}");
}

/// The guide the model is given names a record field's members with their
/// types, so it can answer the record the check promised.
#[test]
fn the_guide_names_a_record_field_s_members_with_their_types() {
    let (asked, _, outcome) = valued_run("Value", json!({ "amount": 5, "currency": "EUR" }));
    assert!(asked[0].contains("`Value` (a record with `amount` (number), `currency` (enum: EUR | USD))"), "{outcome}: {}", asked[0]);
}

/// A record held inside a record, and a list of records, are held to their
/// members at every depth, by the same rule.
#[test]
fn a_nested_record_and_a_list_of_records_are_held_to_their_members() {
    let price = json!({ "net": { "amount": 5, "currency": "EUR" }, "label": "list" });
    let (asked, written, outcome) = valued_run("Price", price.clone());
    assert_eq!(written, Some(Data::from(price)), "{outcome}");
    assert!(asked[0].contains("`Price` (a record with `label` (text), `net` (a record with `amount` (number), `currency` (enum: EUR | USD)))"), "{}", asked[0]);
    let (_, written, outcome) = valued_run("Price", json!({ "net": "5 EUR", "label": "list" }));
    assert_eq!(written, None, "{outcome}");
    assert!(outcome.contains(MISFIT_TWICE), "{outcome}");

    let values = json!([{ "amount": 5, "currency": "EUR" }, { "amount": 7, "currency": "USD" }]);
    let (asked, written, outcome) = valued_run("Values", values.clone());
    assert_eq!(written, Some(Data::from(values)), "{outcome}");
    assert!(asked[0].contains("`Values` (list of a record with `amount` (number), `currency` (enum: EUR | USD))"), "{}", asked[0]);
    let (_, written, outcome) = valued_run("Values", json!([{ "amount": 5, "currency": "EUR" }, "7 USD"]));
    assert_eq!(written, None, "{outcome}");
    assert!(outcome.contains(MISFIT_TWICE), "{outcome}");
}

/// `members(<T>)` lists the choices the check typed `T` as, however `T` is
/// written.
#[test]
fn members_lists_the_choices_the_check_typed_its_type_as_however_it_is_written() {
    let stage = vec!["Won".to_string(), "Lost".to_string()];
    for (written, listed) in [("Kind", vec!["A".to_string(), "B".to_string()]), ("game-[:Deals]->.Stage", stage.clone()), ("S", stage.clone()), ("A", stage)] {
        let source = staged("", &format!("  xs = members(<{written}>)\n  map(xs, (x) => {{ write game-[:notes]-> {{ Title: x }} }})\n"));
        let mut model = Model { reply: Data::from(json!({})), calls: Vec::new() };
        let (titles, outcome) = staged_titles(&source, &mut model);
        assert_eq!(titles, listed, "members(<{written}>): {outcome}");
    }
}

/// A value built as `graph<D>` from a map nobody could type is judged by
/// the type the check gave `D`'s field, whatever form that type is written
/// in: none at all fits only where the check lets the field be absent, and
/// a number is refused only where the check typed the field as text. One
/// row per form the check accepts in a node's field.
#[test]
fn a_built_graph_judges_a_field_by_the_type_the_check_gave_it_whatever_its_form() {
    let declared = "type T = <text>\ntype SS = <S>\ntype K2 = <Kind>\ntype BN = <game-[:Bases]->.Name>\ntype N = <game-[:Deals]->.Stage | null>\n";
    // (form, the check lets it be absent, the check typed it as text)
    let forms = [
        ("text", false, true),
        ("Kind", false, false),
        ("game-[:Deals]->.Stage", false, false),
        ("game-[:Bases]->.Name", false, true),
        ("T", false, true),
        ("S", false, false),
        ("A", false, false),
        ("SS", false, false),
        ("K2", false, false),
        ("BN", false, true),
        ("text | null", true, true),
        ("Kind | null", true, false),
        ("game-[:Deals]->.Stage | null", true, false),
        ("S | null", true, false),
        ("N", true, false),
    ];
    let mut differ = Vec::new();
    for (written, absent, text) in forms {
        let node = format!("{declared}node D {{\n  Stage: <{written}>\n}}\nfunction build(v: <json>) {{\n  return graph<D> {{ ...v }}\n}}\n");
        for (given, fits) in [("{ }", absent), ("{ Stage: 5 }", !text)] {
            let source = staged(&node, &format!("  d = build({given})\n  write game-[:notes]-> {{ Title: \"built\" }}\n"));
            let mut model = Model { reply: Data::from(json!({})), calls: Vec::new() };
            let (titles, outcome) = staged_titles(&source, &mut model);
            if (titles == ["built"]) != fits {
                differ.push(format!("<{written}> given {given}: the check says it {}, the run: {outcome}", if fits { "fits" } else { "does not fit" }));
            }
        }
    }
    assert!(differ.is_empty(), "{differ:#?}");
}

/// Plain JSON as the eval wire writes it, for scripting a JSON host.
fn wire(value: Json) -> Json {
    match value {
        Json::Array(items) => l(items.into_iter().map(wire).collect()),
        Json::Object(map) => json!(["o", map.into_iter().map(|(k, v)| json!([k, wire(v)])).collect::<Vec<_>>()]),
        scalar => scalar,
    }
}

fn model_reply(parsed: Json, microdollars: f64) -> Json {
    o(vec![("parsedJson", wire(parsed)), ("cost", wire_cost("model:test", microdollars))])
}

#[test]
fn an_extraction_runs_the_same_through_the_typed_and_the_json_route() {
    let shape = "node Person: \"each person named\" { name: <text> \"their name\" }";
    let source = movement("", &format!("  people = extract([monster.Name, monster.Slayer], {shape})\n  map(people, (p) => {{ write game-[:notes]-> {{ Title: p.name }} }})\n"));
    assert_eq!(errors(&source), vec![]);
    let field = |value: &str| json!({ "value": value, "evidence": { "item": 0, "quote": value } });
    let reply = json!({ "records": [{ "name": field("Dragon") }, { "name": field("Ada") }] });
    let (mut world, mut model) = (World::default(), Model { reply: Data::from(reply.clone()), calls: Vec::new() });
    let typed = block_on(run(&mut Hosts::new().adapters(&mut world).models(&mut model), &input(&source))).unwrap();
    assert_eq!(titles(&world), vec!["Dragon", "Ada"]);
    assert_eq!(model.calls.len(), 1);
    assert_eq!(model.calls[0].label, "movement_extract_call");
    let blocks = &model.calls[0].blocks;
    assert_eq!(blocks.len(), 3, "two content items and the shape");
    assert_eq!(finished(Ok(typed.clone())).cost, vec![Cost { source: "model:test".into(), microdollars: 7.0 }]);

    let mut json = Wire::new(WireWorld::default(), |label, _| (label == "llm.extractCall.call").then(|| model_reply(reply.clone(), 7.0)));
    let (mut served, mut unused) = (World::default(), Model { reply: Data::Null, calls: Vec::new() });
    let through_json = json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served).models(&mut unused));
    assert_eq!(typed, through_json);
    assert_eq!(json.args_of("llm.extractCall.call").len(), 1);
}

/// The event parameter is the record the event fired on (`eventRecord`), so a
/// write to it updates that record in place, as a write to a traversal alias does.
#[test]
fn a_write_to_the_event_parameter_updates_the_record_the_event_fired_on() {
    let source = movement("", "  write monster { Slayer: \"Grace\" }\n");
    assert_eq!(errors(&source), vec![]);
    let mut world = World::default();
    let typed = block_on(run(&mut Hosts::new().adapters(&mut world), &input(&source))).unwrap();
    let ran = finished(Ok(typed.clone()));
    assert_eq!(ran.writes.len(), 1, "{ran:?}");
    let updates: Vec<&Data> = world.calls.iter().filter(|(method, _)| method == "updateRecord").map(|(_, args)| args).collect();
    assert_eq!(updates.len(), 1, "{:?}", world.calls);
    assert_eq!(updates[0].get("externalId").and_then(Data::as_text), Some("m1"));
    assert_eq!(updates[0].get("recordType").and_then(Data::as_text), Some("Monster"));
    assert_eq!(updates[0].get("fields").and_then(|f| f.get("Slayer")).and_then(Data::as_text), Some("Grace"));
    assert!(world.calls.iter().all(|(method, _)| method != "createRecord"));

    let mut json = Wire::new(WireWorld::default(), |_, _| None);
    let mut served = World::default();
    assert_eq!(typed, json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served)));
}

/// A walk bound to a name is a second name for the walk: a field read off
/// the name reads each landing's field, as the walk read in place does. So
/// both are lists, which 0.17 refuses in a text (MOV_TEXT_PART_LIST), and
/// both are joined, in order, to the same text.
#[test]
fn a_field_of_a_walk_bound_to_a_name_reads_as_the_walk_does() {
    let written = movement("", "  lair = monster-[:Lair]->\n  write game-[:notes]-> { Title: \"bound ${lair.Title}\" }\n");
    assert_eq!(errors(&written).iter().map(|p| p.code.as_str()).collect::<Vec<_>>(), vec!["MOV_TEXT_PART_LIST"]);
    let source = movement("", "  lair = monster-[:Lair]->\n  write game-[:notes]-> { Title: \"bound ${Text.join(Text.sort(lair.Title), \",\")} / walked ${Text.join(Text.sort(monster-[:Lair]->.Title), \",\")}\" }\n");
    assert_eq!(errors(&source), vec![]);
    let mut world = World::default();
    finished(block_on(run(&mut Hosts::new().adapters(&mut world), &input(&source))));
    assert_eq!(titles(&world), vec!["bound Cave / walked Cave"]);
    let mut world = World { lair: vec!["note-1".into(), "note-2".into()], ..World::default() };
    finished(block_on(run(&mut Hosts::new().adapters(&mut world), &input(&source))));
    assert_eq!(titles(&world), vec!["bound Cave,Cave / walked Cave,Cave"]);
}

/// A model call's trace entry names the tier it was written with, the model
/// it ran on and how hard that model thought: `quick` and `careful` run on
/// one model at different efforts, so the model alone cannot tell them apart.
#[test]
fn a_model_call_s_trace_entry_names_its_tier_model_and_effort() {
    let traced_by = |source: &str, reply: Json| -> Vec<Data> { traced_asking(source, None, reply).into_iter().map(Data::from).collect() };
    let of_kind = |entries: &[Data], kind: &str| -> Vec<(Option<String>, Option<String>, Option<String>)> {
        let text = |e: &Data, key: &str| e.get(key).and_then(Data::as_text).map(str::to_string);
        entries.iter().filter(|e| e.get("kind").and_then(Data::as_text) == Some(kind)).map(|e| (text(e, "tier"), text(e, "model"), text(e, "effort"))).collect()
    };

    let shape = "node Person: \"each person named\" { name: <text> \"their name\" }";
    let reply = json!({ "records": [{ "name": { "value": "Ada", "evidence": { "item": 0, "quote": "Ada" } } }] });
    for (settings, expected) in [
        (", { tier: \"quick\" }", (Some("quick".to_string()), Some("sonnet".to_string()), Some("low".to_string()))),
        (", { tier: \"careful\" }", (Some("careful".into()), Some("sonnet".into()), Some("high".into()))),
        ("", (None, Some("sonnet".into()), Some("low".into()))),
    ] {
        let source = movement("", &format!("  people = extract([monster.Slayer], {shape}{settings})\n  map(people, (p) => {{ write game-[:notes]-> {{ Title: p.name }} }})\n"));
        assert_eq!(of_kind(&traced_by(&source, reply.clone()), "extraction"), vec![expected], "{settings}");
    }
}

struct Judging(Verdict, usize);

impl Judge for Judging {
    fn arbitrate(&mut self, arbitration: Arbitration) -> HostFuture<Verdict> {
        self.1 += 1;
        assert_eq!(arbitration.record_type, "Note");
        assert_eq!(arbitration.asserted.get("Title"), Some(&Data::text("Dragon")));
        assert_eq!(arbitration.candidates.as_list().map(<[Data]>::len), Some(2));
        ready(Ok(self.0.clone()))
    }
}

const FUZZY: &str = "  note = write game-[:notes]-> {\n    unique by (FUZZY `Title`)\n    Title: monster.Name\n  }\n";

fn candidates() -> Vec<(String, String)> {
    vec![("note-91".into(), "Dragon Inc".into()), ("note-92".into(), "Dragon Labs".into())]
}

#[test]
fn the_identity_judge_picks_the_record_a_fuzzy_write_is_the_same_through_both_routes() {
    let source = movement("", FUZZY);
    assert_eq!(errors(&source), vec![]);
    let verdict = Verdict { index: Some(1), judge_unavailable: None, cost: vec![Cost { source: "model:judge".into(), microdollars: 11.0 }] };
    let (mut world, mut judge) = (World { candidates: candidates(), ..World::default() }, Judging(verdict, 0));
    let typed = block_on(run(&mut Hosts::new().adapters(&mut world).judge(&mut judge), &input(&source))).unwrap();
    assert_eq!(judge.1, 1);
    assert_eq!(world.updated, vec![("note-92".to_string(), "Dragon".to_string())], "the judge's pick is updated, nothing created");
    assert!(world.notes.is_empty());
    assert_eq!(finished(Ok(typed.clone())).cost, vec![Cost { source: "model:judge".into(), microdollars: 11.0 }]);

    let mut json = Wire::new(WireWorld { candidates: candidates(), ..WireWorld::default() }, |label, _| {
        (label == "llm.arbitrateEntities").then(|| json!({ "index": 1, "cost": [{ "source": "model:judge", "microdollars": 11 }] }))
    });
    let (mut served, mut unused) = (World::default(), Judging(Verdict { index: None, judge_unavailable: None, cost: vec![] }, 0));
    assert_eq!(typed, json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served).judge(&mut unused)));
}

/// A judge that says no match, and one that cannot judge, both leave the
/// write creating a new record, as the JSON route does.
#[test]
fn a_judge_that_declines_or_is_unavailable_leaves_the_write_creating() {
    let source = movement("", FUZZY);
    for verdict in [
        Verdict { index: None, judge_unavailable: None, cost: vec![] },
        Verdict { index: None, judge_unavailable: Some("the judge is asleep".into()), cost: vec![] },
    ] {
        let reason = verdict.judge_unavailable.clone();
        let (mut world, mut judge) = (World { candidates: candidates(), ..World::default() }, Judging(verdict, 0));
        let typed = block_on(run(&mut Hosts::new().adapters(&mut world).judge(&mut judge), &input(&source))).unwrap();
        assert_eq!(titles(&world), vec!["Dragon"], "{typed:?}");
        let mut json = Wire::new(WireWorld { candidates: candidates(), ..WireWorld::default() }, |label, _| {
            (label == "llm.arbitrateEntities").then(|| match &reason {
                Some(reason) => json!({ "index": null, "judgeUnavailable": reason }),
                None => json!({ "index": null }),
            })
        });
        let (mut served, mut unused) = (World::default(), Judging(Verdict { index: None, judge_unavailable: None, cost: vec![] }, 0));
        assert_eq!(typed, json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served).judge(&mut unused)));
    }
}

/// A judge that names a candidate it was not offered could not say: the
/// write creates, and its record notes why, through both routes; so does
/// one whose index is not a candidate's number, on the JSON route.
#[test]
fn a_judge_that_names_no_offered_candidate_leaves_the_write_creating_with_a_note() {
    let source = movement("", FUZZY);
    let note = |ran: &RunResult| ran.writes.first().and_then(|w| w.get("note")).and_then(Data::as_text).map(String::from);
    let (mut world, mut judge) = (World { candidates: candidates(), ..World::default() }, Judging(Verdict { index: Some(7), judge_unavailable: None, cost: vec![] }, 0));
    let typed = block_on(run(&mut Hosts::new().adapters(&mut world).judge(&mut judge), &input(&source))).unwrap();
    assert_eq!(titles(&world), vec!["Dragon"], "{typed:?}");
    assert!(world.updated.is_empty());
    assert_eq!(
        note(&finished(Ok(typed.clone()))).as_deref(),
        Some("judge unavailable: the judge answered candidate 7, which was not offered (2 were, numbered from 0); created rather than merged")
    );
    let mut json = Wire::new(WireWorld { candidates: candidates(), ..WireWorld::default() }, |label, _| (label == "llm.arbitrateEntities").then(|| json!({ "index": 7 })));
    let (mut served, mut unused) = (World::default(), Judging(Verdict { index: None, judge_unavailable: None, cost: vec![] }, 0));
    assert_eq!(typed, json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served).judge(&mut unused)));

    for (index, said) in [(json!("0"), "\"0\""), (json!(-1), "-1"), (json!(0.5), "0.5")] {
        let mut json = Wire::new(WireWorld { candidates: candidates(), ..WireWorld::default() }, move |label, _| (label == "llm.arbitrateEntities").then(|| json!({ "index": index.clone() })));
        let (mut served, mut unused) = (World::default(), Judging(Verdict { index: None, judge_unavailable: None, cost: vec![] }, 0));
        let ran = finished(Ok(json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served).judge(&mut unused))));
        assert_eq!(
            note(&ran).as_deref(),
            Some(format!("judge unavailable: the judge answered {said}, which is not a candidate's number; created rather than merged").as_str()),
            "{said}"
        );
    }
}

/// A judge that says it was unavailable could not say, whatever index it
/// sent beside that: the write creates, and its record notes why.
#[test]
fn a_judge_unavailable_with_an_index_leaves_the_write_creating_with_a_note() {
    let source = movement("", FUZZY);
    let verdict = Verdict { index: Some(0), judge_unavailable: Some("the judge is asleep".into()), cost: vec![] };
    let (mut world, mut judge) = (World { candidates: candidates(), ..World::default() }, Judging(verdict, 0));
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).judge(&mut judge), &input(&source))));
    assert_eq!(titles(&world), vec!["Dragon"], "{ran:?}");
    assert!(world.updated.is_empty(), "nothing merged into: {:?}", world.updated);
    assert_eq!(
        ran.writes.first().and_then(|w| w.get("note")).and_then(Data::as_text),
        Some("judge unavailable: the judge is asleep; created rather than merged")
    );
}

/// A judge's long message is cut where it enters the engine, so a match's
/// miss carries the cut text, and the words after it are kept whole.
#[test]
fn a_judge_s_long_message_is_cut_in_a_match_s_miss() {
    let source = movement("", "  found = match game-[:notes]-> { unique by (FUZZY `Title`), Title: monster.Name }\n");
    assert_eq!(errors(&source), vec![]);
    let long = format!("the judge says {}é", "x".repeat(10 * 1024));
    let verdict = Verdict { index: None, judge_unavailable: Some(long.clone()), cost: vec![] };
    let (mut world, mut judge, mut traced) = (World { candidates: candidates(), ..World::default() }, Judging(verdict, 0), Traced::default());
    finished(block_on(run(&mut Hosts::new().adapters(&mut world).judge(&mut judge).trace(&mut traced), &input(&source))));
    let missed = warnings(&traced);
    assert_eq!(missed.len(), 1, "{missed:?}");
    let message = &missed[0];
    assert!(message.contains("(judge unavailable: the judge says xxx"), "{}", &message[..200]);
    assert!(message.contains(&format!("… [cut from {} bytes])", long.len())), "{}", &message[message.len().saturating_sub(200)..]);
    assert!(message.ends_with("the judge was unavailable, so the match was treated as finding nothing"), "{}", &message[message.len().saturating_sub(200)..]);
    assert!(message.len() < 2 * 1024, "{} bytes", message.len());
}

struct Library {
    read: Vec<FileRef>,
    rendered: Vec<(String, String)>,
}

impl Files for Library {
    fn render(&mut self, content: &str, kind: &str) -> HostFuture<FileRef> {
        self.rendered.push((content.into(), kind.into()));
        ready(Ok(FileRef::made(2, FileDescriptor { name: Some("made.txt".into()), content_type: Some("text/plain".into()), size: Some(content.len() as f64), handle: Some("blob-2".into()) })))
    }
    fn file_text(&mut self, file: &FileRef, _budget: &Json) -> HostFuture<(FileText, Vec<Cost>)> {
        self.read.push(file.clone());
        ready(Ok((FileText::Text { text: "The scroll says hi".into(), raw_text_id: None }, vec![Cost { source: "file:ocr".into(), microdollars: 3.0 }])))
    }
}

#[test]
fn a_file_is_read_and_a_file_is_made_the_same_through_both_routes() {
    let source = movement("", "  text = File.read(monster.Scroll)\n  doc = File.from(\"copy: ${text}\", \"text\")\n  write game-[:notes]-> { Title: coalesce(text, \"\"), Attachment: doc }\n");
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut library) = (World::default(), Library { read: Vec::new(), rendered: Vec::new() });
    let typed = block_on(run(&mut Hosts::new().adapters(&mut world).files(&mut library), &input(&source))).unwrap();
    assert_eq!(library.read.iter().map(|f| f.id).collect::<Vec<_>>(), vec![1], "the host is handed back the file it made");
    assert_eq!(library.rendered, vec![("copy: The scroll says hi".to_string(), "text".to_string())]);
    assert_eq!(titles(&world), vec!["The scroll says hi"]);
    let attachment = world.calls.iter().find(|(m, _)| m == "createRecord").and_then(|(_, a)| a.get("fields")).and_then(|f| f.get("Attachment")).cloned();
    assert!(matches!(attachment, Some(Data::File(FileRef { id: 2, .. }))), "{attachment:?}");
    assert_eq!(finished(Ok(typed.clone())).cost, vec![Cost { source: "file:ocr".into(), microdollars: 3.0 }]);

    let mut json = Wire::new(WireWorld::default(), |label, _| match label {
        "files.resolveFileText" => Some(o(vec![("text", json!("The scroll says hi")), ("cost", wire_cost("file:ocr", 3.0))])),
        "files.render" => Some(json!(["F", 2, { "name": "made.txt", "contentType": "text/plain", "size": 24.0, "handle": "blob-2" }])),
        _ => None,
    });
    let (mut served, mut unused) = (World::default(), Library { read: Vec::new(), rendered: Vec::new() });
    assert_eq!(typed, json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served).files(&mut unused)));
}

struct Plugins(Vec<PluginCall>);

impl Modules for Plugins {
    fn invoke(&mut self, call: PluginCall) -> HostFuture<PluginReply> {
        self.0.push(call);
        ready(Ok(PluginReply { text: Some("looked up".into()), cost: vec![Cost { source: "plugin:lookup".into(), microdollars: 5.0 }], ..PluginReply::default() }))
    }
}

#[test]
fn a_plugin_call_runs_the_same_through_both_routes() {
    let source = movement("import { lookup } from plugins\n", "  hit = lookup(monster.Name)\n  write game-[:notes]-> { Title: hit }\n");
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut plugins) = (World::default(), Plugins(Vec::new()));
    let typed = block_on(run(&mut Hosts::new().adapters(&mut world).modules(&mut plugins), &input(&source))).unwrap();
    assert_eq!(titles(&world), vec!["looked up"]);
    assert_eq!(plugins.0.len(), 1);
    assert_eq!((plugins.0[0].plugin.as_str(), plugins.0[0].config.get("q")), ("lookup", Some(&Data::text("Dragon"))));
    assert_eq!(finished(Ok(typed.clone())).cost, vec![Cost { source: "plugin:lookup".into(), microdollars: 5.0 }]);

    let mut json = Wire::new(WireWorld::default(), |label, _| {
        (label == "llm.transforms.invoke").then(|| o(vec![("text", json!("looked up")), ("cost", wire_cost("plugin:lookup", 5.0))]))
    });
    let (mut served, mut unused) = (World::default(), Plugins(Vec::new()));
    assert_eq!(typed, json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served).modules(&mut unused)));
}

/// A plugin that answers what it was asked for with one fixed reply.
struct Answers(PluginReply);

impl Modules for Answers {
    fn invoke(&mut self, _call: PluginCall) -> HostFuture<PluginReply> {
        ready(Ok(self.0.clone()))
    }
}

/// The trace a run appends, entry by entry, and how many appends it took.
#[derive(Default)]
struct Traced(Vec<Data>, usize);

impl Trace for Traced {
    fn append(&mut self, entries: Vec<Data>) -> HostFuture<()> {
        self.0.extend(entries);
        self.1 += 1;
        ready(Ok(()))
    }
}

fn answered(source: &str, reply: PluginReply) -> (Outcome, World, Traced) {
    assert_eq!(errors(source), vec![]);
    let (mut world, mut traced) = (World::default(), Traced::default());
    let outcome = block_on(run(&mut Hosts::new().adapters(&mut world).modules(&mut Answers(reply)).trace(&mut traced), &input(source))).unwrap();
    (outcome, world, traced)
}

const WEIGHED: &str = "  p = weigh(monster.Name)\n  if (p >= 0.5) {\n    write game-[:notes]-> { Title: \"heavy\" }\n  }\n";

fn warnings(traced: &Traced) -> Vec<String> {
    traced.0.iter().filter(|e| e.get("kind").and_then(Data::as_text) == Some("warning")).filter_map(|e| e.get("message").and_then(Data::as_text).map(str::to_string)).collect()
}

#[test]
fn a_plugin_s_plain_value_arrives_as_the_type_it_declares() {
    let weighed = movement("import { weigh } from plugins\n", WEIGHED);
    let number = PluginReply { data: Some(Data::map([("value", Data::Number(0.8))])), ..PluginReply::default() };
    let (outcome, world, traced) = answered(&weighed, number);
    finished(Ok(outcome));
    assert_eq!(titles(&world), vec!["heavy"]);
    assert_eq!(warnings(&traced), Vec::<String>::new());

    let tagged = movement("import { tags } from plugins\n", "  t = tags(monster.Name)\n  write game-[:notes]-> { Title: coalesce(first(t), \"none\") }\n");
    let list = PluginReply { data: Some(Data::map([("value", Data::List(vec![Data::text("scaly"), Data::text("old")]))])), ..PluginReply::default() };
    let (outcome, world, _) = answered(&tagged, list);
    finished(Ok(outcome));
    assert_eq!(titles(&world), vec!["scaly"]);
}

#[test]
fn a_number_answered_as_its_text_is_read_as_the_number_under_0_12() {
    let weighed = movement("import { weigh } from plugins\n", WEIGHED);
    let as_text = PluginReply { text: Some(" 0.8".into()), ..PluginReply::default() };
    let (outcome, world, traced) = answered(&weighed, as_text);
    finished(Ok(outcome));
    assert_eq!(titles(&world), vec!["heavy"]);
    assert_eq!(warnings(&traced), Vec::<String>::new());
}

#[test]
fn a_value_outside_its_declared_type_runs_on_as_text_and_is_noted_under_0_12() {
    let weighed = movement("import { weigh } from plugins\n", "  p = weigh(monster.Name)\n  write game-[:notes]-> { Title: \"${p}\" }\n");
    let as_text = PluginReply { text: Some("heavy-ish".into()), ..PluginReply::default() };
    let (outcome, world, traced) = answered(&weighed, as_text);
    finished(Ok(outcome));
    assert_eq!(titles(&world), vec!["heavy-ish"]);
    let noted = warnings(&traced);
    assert_eq!(noted.len(), 1, "{:?}", traced.0);
    assert!(noted[0].contains("'weigh' declares it hands back number, and it handed back string"), "{}", noted[0]);
}

/// A model that refuses on its budget ends the run as the JSON route's
/// budget refusal does, not as a host fault.
struct Broke;

impl Models for Broke {
    fn call(&mut self, _call: ModelCall) -> HostFuture<ModelReply> {
        ready(Err(HostFailure::budget("no budget left for this call")))
    }
}

#[test]
fn a_model_that_refuses_on_budget_fails_the_run_as_the_json_route_does() {
    let source = movement(REPLY, "  line = extractOne([monster.Slayer], Reply)?.Line\n  write game-[:notes]-> { Title ?: line }\n");
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut broke) = (World::default(), Broke);
    let typed = block_on(run(&mut Hosts::new().adapters(&mut world).models(&mut broke), &input(&source))).unwrap();
    assert!(world.notes.is_empty());
    let mut json = Wire::new(WireWorld::default(), |label, _| {
        (label == "llm.extractCall.call").then(|| o(vec![("error", o(vec![("kind", json!("budget")), ("message", json!("no budget left for this call"))]))]))
    });
    let (mut served, mut unused) = (World::default(), Broke);
    let through_json = json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served).models(&mut unused));
    assert_eq!(typed, through_json);
    assert!(matches!(&typed, Outcome::Failed(f) if f.message.contains("no budget left")), "{typed:?}");
}

const TICKET: &str = "  t = write game-[:tickets]-> { Subject: monster.Name }\n  r = await t-[:Reply]->\n  write game-[:notes]-> { Title: coalesce(r.Body, \"\") }\n";

/// The answers a JSON host gives the waits family for a run whose one wait
/// (`w1`) has `arrivals` logged after its mark, each `(identity, body)`.
fn wait_answers(arrivals: Vec<(&'static str, &'static str)>) -> impl FnMut(&str, &Json) -> Option<Json> {
    move |label, _| match label {
        "park.waits.mark" => Some(json!({ "mark": 0 })),
        "park.waits.open" => Some(json!({ "waitId": "w1" })),
        "park.waits.arrivals" => {
            let listed = arrivals
                .iter()
                .enumerate()
                .map(|(seq, (identity, body))| {
                    o(vec![
                        ("seq", json!(seq + 1)),
                        ("identity", json!(identity)),
                        ("landing", o(vec![("recordId", json!(identity)), ("recordType", json!("Reply")), ("fields", o(vec![("Body", json!(body))]))])),
                    ])
                })
                .collect();
            Some(o(vec![("arrivals", l(listed))]))
        }
        "park.waits.note" => Some(json!({ "counts": true })),
        "park.sink.commitAwaitPark" => Some(Json::Null),
        _ => None,
    }
}

#[test]
fn an_await_on_an_adapter_record_parks_and_resumes_when_the_reply_arrives() {
    let source = movement("", TICKET);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(&parked, Outcome::Parked(ran) if ran.parked_address.is_some()), "{parked:?}");
    assert!(world.notes.is_empty() && parks.timers.is_empty());
    let [park] = parks.wait_parks.as_slice() else { panic!("{:?}", parks.wait_parks) };
    let [wait] = parks.waits.as_slice() else { panic!("one wait") };
    assert_eq!((park.wait_id.as_str(), wait.edge.as_str()), ("w1", "Reply"));
    assert!(wait.key().starts_with("ticket:ticket-"), "{}", wait.key());

    // The reply arrives; the awaiting statement is entered again.
    let key = wait.key().to_string();
    parks.reply_arrives(&key, "reply-1", "Thanks");
    let park = parks.wait_parks.remove(0);
    let calls_before_resume = world.calls.len();
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &park.state, Wake::Arrival)).unwrap();
    assert_eq!(titles(&world), vec!["Thanks"]);
    assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    // Re-entered, the await reads the log: it never lists the edge again.
    assert!(world.calls[calls_before_resume..].iter().all(|(method, _)| method != "getRelated"));

    // The JSON route: the same two segments, answered by hand.
    let mut json = Wire::new(WireWorld::default(), wait_answers(vec![]));
    let (mut served, mut store) = (World::default(), Parks::default());
    let through_json = json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served).store(&mut store));
    assert_eq!(parked, through_json);
    let committed = json.args_of("park.sink.commitAwaitPark");
    assert_eq!(committed.len(), 1);
    assert_eq!((committed[0]["state"].clone(), committed[0]["address"].clone()), (park.state.0.clone(), json!(park.address)));
    assert_eq!(committed[0]["waitId"], json!("w1"));
    let opened = json.args_of("park.waits.open");
    assert_eq!((opened[0]["adapterType"].clone(), opened[0]["edge"].clone(), opened[0]["key"].clone(), opened[0]["since"].clone()), (json!("world"), json!("Reply"), json!(key), json!(0)));
    let mut json = Wire::new(WireWorld { calls: calls_before_resume, ..WireWorld::default() }, wait_answers(vec![("reply-1", "Thanks")]));
    let through_json = json.drive(&input(&source), Entry::Resume { state: &park.state, reenter: true }, &mut Hosts::new().adapters(&mut served).store(&mut store));
    assert_eq!(resumed, through_json);
}

/// A reply that has not arrived keeps the flow parked: re-entering the
/// await reads the log again rather than stepping past it.
#[test]
fn an_await_woken_early_parks_again_instead_of_stepping_past() {
    let source = movement("", TICKET);
    let (mut world, mut parks) = (World::default(), Parks::default());
    block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    let park = parks.wait_parks.remove(0);
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &park.state, Wake::Arrival)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
    assert_eq!(parks.wait_parks.len(), 1);
    assert_eq!(parks.waits.len(), 1, "the re-entered await keeps its wait");
    assert!(world.notes.is_empty());
}

/// The JSON route's requests, labelled `family.method` (an adapter call by
/// its method), for `body` run against `answer`.
fn labels(body: &str, answer: impl FnMut(&str, &Json) -> Option<Json>) -> Vec<String> {
    labels_of(&movement("", body), answer)
}

/// `labels` for a whole movement's source.
fn labels_of(source: &str, answer: impl FnMut(&str, &Json) -> Option<Json>) -> Vec<String> {
    let source = source.to_string();
    assert_eq!(errors(&source), vec![]);
    let mut json = Wire::new(WireWorld::default(), answer);
    let (mut served, mut store) = (World::default(), Parks::default());
    json.drive(&input(&source), Entry::Run, &mut Hosts::new().adapters(&mut served).store(&mut store));
    json.seen
        .iter()
        .map(|(label, args)| match args.get("method").and_then(Json::as_str) {
            Some(method) if label == "adapters.call" => format!("adapters.call {method}"),
            _ => label.clone(),
        })
        .collect()
}

/// `wanted` appears in `labels` in this order (other requests between).
fn order(labels: &[String], wanted: &[&str]) -> Result<(), String> {
    let mut at = 0;
    for want in wanted {
        match labels[at..].iter().position(|label| label == want) {
            Some(found) => at += found + 1,
            None => return Err(format!("no '{want}' after {:?} in {labels:?}", &labels[..at])),
        }
    }
    Ok(())
}

#[test]
fn the_mark_is_taken_before_the_write_and_the_wait_opens_after_it() {
    let labels = labels("  msg = write game-[:tickets]-> { Subject: monster.Name }\n  i = await msg-[:Reply]->\n", wait_answers(vec![]));
    assert_eq!(order(&labels, &["park.waits.mark", "adapters.call createRecord", "adapters.call awaitKeys", "park.waits.open", "park.sink.commitAwaitPark"]), Ok(()));
}

#[test]
fn an_iterable_await_binds_an_existing_member_without_parking() {
    let source = movement("", TICKET);
    let (mut world, mut parks) = (World::default(), Parks::default());
    // The ticket the write makes is `ticket-1`: it already holds a reply.
    world.replies.push(("*".into(), "Already".into()));
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))));
    assert_eq!(ran.parked_address, None);
    assert_eq!(titles(&world), vec!["Already"]);
    assert!(parks.wait_parks.is_empty());
    assert!(world.calls.iter().any(|(method, args)| method == "getRelated" && args.get("fieldId").and_then(Data::as_text) == Some("Reply")));
    // The member it took is noted, so a later arrival of it counts no more.
    assert_eq!(parks.waits[0].noted, vec![("reply-0".to_string(), true)]);
}

#[test]
fn await_new_never_lists_and_binds_a_logged_arrival() {
    let source = movement("", &TICKET.replace("await t-", "await new t-"));
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    // One reply already on the ticket, which `await new` never reads; one
    // that lands after the mark the write took, which it binds.
    world.replies.push(("*".into(), "Already".into()));
    parks.landing_as_it_opens.push(("reply-9".into(), "Logged".into()));
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))));
    assert_eq!(ran.parked_address, None);
    assert_eq!(titles(&world), vec!["Logged"]);
    assert!(world.calls.iter().all(|(method, _)| method != "getRelated"), "{:?}", world.calls.iter().map(|(m, _)| m).collect::<Vec<_>>());
    assert!(parks.wait_parks.is_empty());
}

/// Each of 0.17's conversions in a wait's WHERE: the run evaluates it on
/// each arrival it judges and binds the first it holds for (the second
/// reply, a date and time written with a space; the first is no date).
#[test]
fn a_wait_s_where_evaluates_each_conversion_on_each_arrival() {
    for filter in [
        "Number.toText(Text.length(r.Body)) == \"16\"",
        "Boolean.toText(Text.length(r.Body) > 4) == \"true\"",
        "DateTime.parse(r.Body) != null",
        "DateTime.toDate(DateTime.parse(r.Body)) == Date.parse(\"2026-03-12\")",
        "DateTime.format(DateTime.parse(r.Body), \"HH:mm\") == \"10:00\"",
    ] {
        let body = format!("  t = write game-[:tickets]-> {{ Subject: monster.Name }}\n  r = await new t-[r:Reply WHERE {filter}]->\n  write game-[:notes]-> {{ Title: r.Body }}\n");
        let source = movement("", &body);
        assert_eq!(errors(&source), vec![], "{filter}");
        let (mut world, mut parks) = (World::default(), Parks::default());
        parks.landing_as_it_opens.push(("reply-1".into(), "soon".into()));
        parks.landing_as_it_opens.push(("reply-2".into(), "2026-03-12 10:00".into()));
        let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))));
        assert_eq!(ran.parked_address, None, "{filter}");
        assert_eq!(titles(&world), vec!["2026-03-12 10:00"], "{filter}");
        assert_eq!(parks.waits[0].noted, vec![("reply-1".to_string(), false), ("reply-2".to_string(), true)], "{filter}");
    }
}

/// 0.17's concat takes text: in a wait's WHERE the rewritten concat
/// (`Number.toText` around the number) is judged on each arrival as the old
/// concat of the number was (evaluated here as the run evaluates a WHERE;
/// this release's checker refuses the old program), and the wait binds the
/// same arrival.
#[test]
fn a_wait_s_rewritten_concat_takes_the_arrival_the_old_one_took() {
    let filter = "Text.concat(\"n\", Number.toText(Text.length(r.Body))) == \"n16\"";
    let body = format!("  t = write game-[:tickets]-> {{ Subject: monster.Name }}\n  r = await new t-[r:Reply WHERE {filter}]->\n  write game-[:notes]-> {{ Title: r.Body }}\n");
    let source = movement("", &body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let arrivals = ["soon", "2026-03-12 10:00"];
    for (n, text) in arrivals.iter().enumerate() {
        parks.landing_as_it_opens.push((format!("reply-{}", n + 1), (*text).into()));
    }
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))));
    assert_eq!(ran.parked_address, None);
    assert_eq!(titles(&world), vec!["2026-03-12 10:00"]);
    let old: Vec<(String, bool)> = arrivals
        .iter()
        .enumerate()
        .map(|(n, text)| (format!("reply-{}", n + 1), super::text_joined::evaluated("Text.concat(\"n\", Text.length(body)) == \"n16\"", serde_json::json!({ "body": text })) == serde_json::json!(true)))
        .collect();
    assert_eq!(parks.waits[0].noted, old);
}

/// A plugin that answers whether `q` is on the guild's roll of slayers.
struct Roll {
    slayers: Vec<&'static str>,
    asked: Vec<Data>,
}

impl Modules for Roll {
    fn invoke(&mut self, call: PluginCall) -> HostFuture<PluginReply> {
        let on_roll = call.config.get("q").and_then(Data::as_text).is_some_and(|q| self.slayers.contains(&q));
        self.asked.push(call.config);
        ready(Ok(PluginReply { data: Some(Data::map([("value", Data::Bool(on_roll))])), ..PluginReply::default() }))
    }
}

/// A wait's WHERE may call a pure plugin, as a listen's filter may: the run
/// asks it of each arrival it judges, and binds the first it answers for.
#[test]
fn a_wait_s_where_asks_a_pure_plugin_of_each_arrival() {
    let body = "  t = write game-[:tickets]-> { Subject: monster.Name }
  r = await new t-[r:Reply WHERE roll.isSlayer(r.Body)]->
  write game-[:notes]-> { Title: r.Body }
";
    let source = movement("import { `@guild/roll` as roll } from plugins\n", body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    parks.landing_as_it_opens.push(("reply-1".into(), "Bob".into()));
    parks.landing_as_it_opens.push(("reply-2".into(), "Ada".into()));
    let mut roll = Roll { slayers: vec!["Ada"], asked: Vec::new() };
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut roll), &input(&source))));
    assert_eq!(ran.parked_address, None);
    assert_eq!(titles(&world), vec!["Ada"]);
    assert_eq!(roll.asked, vec![Data::map([("q", Data::text("Bob"))]), Data::map([("q", Data::text("Ada"))])]);
    assert_eq!(parks.waits[0].noted, vec![("reply-1".to_string(), false), ("reply-2".to_string(), true)]);
}

/// The options of a pure plugin, written in place in a wait's WHERE, are
/// sent with each arrival it judges, as a call's are anywhere else. Before,
/// the check refused the record (MOV_AWAIT_IMPURE_WHERE), where a listen's
/// filter took it.
#[test]
fn a_wait_s_where_sends_a_pure_plugin_its_options() {
    let body = "  t = write game-[:tickets]-> { Subject: monster.Name }
  r = await new t-[r:Reply WHERE roll.isSlayerOf(r.Body, { guild: \"north\" })]->
  write game-[:notes]-> { Title: r.Body }
";
    let source = movement("import { `@guild/roll` as roll } from plugins\n", body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    parks.landing_as_it_opens.push(("reply-1".into(), "Ada".into()));
    let mut roll = Roll { slayers: vec!["Ada"], asked: Vec::new() };
    finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut roll), &input(&source))));
    assert_eq!(titles(&world), vec!["Ada"]);
    assert_eq!(roll.asked, vec![Data::map([("q", Data::text("Ada")), ("guild", Data::text("north"))])]);
}

/// The options a wait's WHERE writes in place are sent on a resume too: the
/// run parks with no reply, the reply arrives, and the WHERE is judged on it
/// as on a first arrival.
#[test]
fn a_wait_s_where_sends_a_pure_plugin_its_options_on_a_resume() {
    let body = "  t = write game-[:tickets]-> { Subject: monster.Name }
  r = await new t-[r:Reply WHERE roll.isSlayerOf(r.Body, { guild: \"north\" })]->
  write game-[:notes]-> { Title: r.Body }
";
    let source = movement("import { `@guild/roll` as roll } from plugins\n", body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let mut roll = Roll { slayers: vec!["Ada"], asked: Vec::new() };
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut roll), &input(&source))).unwrap();
    assert!(matches!(&parked, Outcome::Parked(ran) if ran.parked_address.is_some()), "{parked:?}");
    let (_, key) = parks.wait_on("Reply");
    parks.reply_arrives(&key, "reply-1", "Ada");
    let park = parks.wait_parks.remove(0);
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut roll), &input(&source), &park.state, Wake::Arrival)).unwrap();
    assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    assert_eq!(titles(&world), vec!["Ada"]);
    assert_eq!(roll.asked, vec![Data::map([("q", Data::text("Ada")), ("guild", Data::text("north"))])]);
}

/// A plugin that answers the slayer of the guild's roll a name is, as a
/// record, and no record for a name not on it.
struct Ranks {
    asked: Vec<Data>,
}

impl Modules for Ranks {
    fn invoke(&mut self, call: PluginCall) -> HostFuture<PluginReply> {
        let rank = match call.config.get("q").and_then(Data::as_text) {
            Some("Ada") => Some("master"),
            Some("Bob") => Some("novice"),
            _ => None,
        };
        let name = call.config.get("q").and_then(Data::as_text).unwrap_or_default().to_string();
        self.asked.push(call.config);
        let data = match (rank, name.as_str()) {
            (Some(rank), _) => Some(Data::map([("Name", Data::text(&name)), ("Rank", Data::text(rank))])),
            // `data: {}`: a record whose every field is absent, not none.
            (None, "Zed") => Some(Data::map(Vec::<(&str, Data)>::new())),
            (None, _) => None,
        };
        // Text alone is no answer to a record output: not none, not a record.
        let text = (name == "Txt").then(|| "some prose".to_string());
        ready(Ok(PluginReply { data, text, ..PluginReply::default() }))
    }
}

/// A wait's WHERE may read a field of a pure plugin's record answer: no
/// record leaves the field absent, so the arrival is not the one waited for.
#[test]
fn a_wait_s_where_reads_a_field_of_a_pure_plugin_s_record_answer() {
    let body = "  t = write game-[:tickets]-> { Subject: monster.Name }
  r = await new t-[r:Reply WHERE roll.slayerNamed(r.Body)?.Rank == \"master\"]->
  write game-[:notes]-> { Title: r.Body }
";
    let source = movement("import { `@guild/roll` as roll } from plugins\n", body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    parks.landing_as_it_opens.push(("reply-1".into(), "Cy".into()));
    parks.landing_as_it_opens.push(("reply-2".into(), "Bob".into()));
    parks.landing_as_it_opens.push(("reply-3".into(), "Ada".into()));
    let mut ranks = Ranks { asked: Vec::new() };
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut ranks), &input(&source))));
    assert_eq!(ran.parked_address, None);
    assert_eq!(titles(&world), vec!["Ada"]);
    assert_eq!(ranks.asked.len(), 3);
    assert_eq!(parks.waits[0].noted, vec![("reply-1".to_string(), false), ("reply-2".to_string(), false), ("reply-3".to_string(), true)]);
}

/// A record answer that may be none, bound to a name: absent when the
/// plugin answers none, read with `?.`.
#[test]
fn a_bound_record_answer_that_may_be_none_is_absent_when_none_is_answered() {
    let body = "  s = roll.slayerNamed(monster.Name)
  write game-[:notes]-> { Title: coalesce(s?.Rank, \"none\") }
  write game-[:notes]-> { Title: s == null ? \"nobody\" : \"somebody\" }
";
    let source = movement("import { `@guild/roll` as roll } from plugins\n", body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let mut ranks = Ranks { asked: Vec::new() };
    finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut ranks), &input(&source))));
    assert_eq!(titles(&world), vec!["none", "nobody"]);
}

/// An answer with no `data` is none; `data: {}` is a record whose fields are
/// each absent, which only a record whose fields may all be absent can be.
#[test]
fn an_empty_data_is_a_record_of_absent_fields_where_every_field_may_be_absent() {
    let body = "  g = roll.guestNamed(\"Zed\")
  n = roll.guestNamed(\"Cy\")
  write game-[:notes]-> { Title: g == null ? \"nobody\" : \"somebody\" }
  write game-[:notes]-> { Title: n == null ? \"nobody\" : \"somebody\" }
  write game-[:notes]-> { Title: coalesce(g?.Nickname, \"anon\") }
";
    let source = movement("import { `@guild/roll` as roll } from plugins\n", body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let mut ranks = Ranks { asked: Vec::new() };
    finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut ranks), &input(&source))));
    assert_eq!(titles(&world), vec!["somebody", "nobody", "anon"]);
}

#[test]
fn an_empty_data_for_a_record_with_a_required_field_is_refused_as_malformed() {
    for body in ["  s = roll.slayerNamed(\"Zed\")\n  write game-[:notes]-> { Title: coalesce(s?.Rank, \"none\") }\n", "  write game-[:notes]-> { Title: coalesce(roll.slayerNamed(\"Zed\")?.Rank, \"none\") }\n"] {
        let source = movement("import { `@guild/roll` as roll } from plugins\n", body);
        assert_eq!(errors(&source), vec![]);
        let (mut world, mut parks) = (World::default(), Parks::default());
        let mut ranks = Ranks { asked: Vec::new() };
        let outcome = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut ranks), &input(&source))).unwrap();
        let Outcome::Failed(failure) = outcome else { panic!("{outcome:?}") };
        assert!(failure.message.contains("empty `data`") && failure.message.contains("field Name"), "{}", failure.message);
        assert_eq!(titles(&world), Vec::<&str>::new());
    }
}

#[test]
fn a_text_only_answer_for_a_record_that_may_be_none_is_refused_as_malformed() {
    for body in ["  s = roll.slayerNamed(\"Txt\")\n  write game-[:notes]-> { Title: coalesce(s?.Rank, \"none\") }\n", "  write game-[:notes]-> { Title: coalesce(roll.slayerNamed(\"Txt\")?.Rank, \"none\") }\n"] {
        let source = movement("import { `@guild/roll` as roll } from plugins\n", body);
        assert_eq!(errors(&source), vec![]);
        let (mut world, mut parks) = (World::default(), Parks::default());
        let mut ranks = Ranks { asked: Vec::new() };
        let outcome = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut ranks), &input(&source))).unwrap();
        let Outcome::Failed(failure) = outcome else { panic!("{outcome:?}") };
        assert!(failure.message.contains("@guild/roll/slayerNamed") && failure.message.contains("text"), "{}", failure.message);
        assert_eq!(titles(&world), Vec::<&str>::new());
    }
}

/// A record answered, bound to a name that may be none: it is present, and
/// its fields read as the plugin gave them; a call's field read in a run
/// body reads the same.
#[test]
fn a_bound_record_answer_that_was_answered_is_present() {
    let body = "  s = roll.slayerNamed(monster.Slayer)
  write game-[:notes]-> { Title: coalesce(s?.Rank, \"none\") }
  write game-[:notes]-> { Title: s == null ? \"nobody\" : \"somebody\" }
  rank = roll.slayerNamed(monster.Slayer)?.Rank
  write game-[:notes]-> { Title: coalesce(rank, \"none\") }
";
    let source = movement("import { `@guild/roll` as roll } from plugins\n", body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let mut ranks = Ranks { asked: Vec::new() };
    finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut ranks), &input(&source))));
    assert_eq!(titles(&world), vec!["master", "somebody", "master"]);
}

#[test]
fn a_captured_value_is_parked_and_used_on_resume_though_the_record_changed() {
    let body = "  t = write game-[:tickets]-> { Subject: monster.Name }
  r = await t-[r:Reply WHERE r.Body == monster.Slayer]->
  write game-[:notes]-> { Title: coalesce(r.Body, \"\") }
";
    let source = movement("", body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let park = parks.wait_parks.remove(0);
    // The slayer read when the wait was reached was Ada; the record says Bob now.
    world.fields_now.push(("Slayer".into(), "Bob".into()));
    let key = parks.waits[0].key().to_string();
    parks.reply_arrives(&key, "reply-1", "Bob");
    parks.reply_arrives(&key, "reply-2", "Ada");
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &park.state, Wake::Arrival)).unwrap();
    assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    assert_eq!(titles(&world), vec!["Ada"]);
    assert_eq!(parks.waits[0].noted, vec![("reply-1".to_string(), false), ("reply-2".to_string(), true)]);
}

/// A record deleted while the run waits on it leaves the wait waiting:
/// nothing after the `await` runs, and the run stays parked. Gone before
/// its wait opened (`awaitKeys` answers `gone`), its wait opens without a
/// key, so the host can say the run is stranded on it, and nothing wakes it.
#[test]
fn a_deleted_record_leaves_its_wait_and_the_run_parked() {
    let body = "  t = write game-[:tickets]-> { Subject: monster.Name }
  r = await t-[:Reply]->
  write game-[:notes]-> { Title: \"after ${r.Body}\" }
";
    let source = movement("", body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    world.gone.push("*".into());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    assert_eq!(parks.waits.iter().map(|w| (w.edge.as_str(), w.key.as_deref())).collect::<Vec<_>>(), [("Reply", None)]);
    assert_eq!(parks.wait_parks.iter().map(|p| p.wait_id.as_str()).collect::<Vec<_>>(), [parks.waits[0].id.as_str()]);
    assert!(parks.wait_wakes.is_empty(), "{:?}", parks.wait_wakes);
    assert_eq!(titles(&world), Vec::<&str>::new());

    // Deleted while the run waits: the gone arrival is no answer, so the
    // resumed await parks on its wait again and asks no wake.
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let park = parks.wait_parks.remove(0);
    let key = parks.waits[0].key().to_string();
    parks.log.push(Logged { edge: "Reply".into(), key, identity: String::new(), landing: Data::Null, gone: true });
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &park.state, Wake::Arrival)).unwrap();
    assert!(matches!(resumed, Outcome::Parked(_)), "{resumed:?}");
    assert_eq!(parks.wait_parks.len(), 1, "parked on the same wait again");
    assert_eq!(parks.wait_parks[0].wait_id, parks.waits[0].id);
    assert!(parks.wait_wakes.is_empty(), "a gone record wakes nothing: {:?}", parks.wait_wakes);
    assert_eq!(titles(&world), Vec::<&str>::new());
}

#[test]
fn a_park_of_state_version_2_is_refused_naming_0_12() {
    let source = movement("", TICKET);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let state = ParkedState(json!(["o", [["version", 2], ["address", "s1"], ["bindingName", "r"], ["scopeChain", ["l", []]]]]));
    let refused = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
    let Outcome::Failed(failure) = refused else { panic!("{refused:?}") };
    assert!(failure.message.contains("this run parked under listen-fire 0.12 (park state 2); this engine resumes park states 3 and 4"), "{}", failure.message);
}

/// 0.13's park state (3) reads as 4 when it holds no `lazy` walk.
#[test]
fn a_park_of_state_version_3_without_a_lazy_walk_resumes() {
    let sleep = movement("", "  await sleep(1h)\n  write game-[:notes]-> { Title: \"done\" }\n");
    let (mut world, mut parks) = (World::default(), Parks::default());
    block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&sleep))).unwrap();
    let ParkedState(mut state) = parks.timers.pop().unwrap().state;
    let version = state[1].as_array_mut().unwrap().iter_mut().find(|member| member[0] == "version").unwrap();
    assert_eq!(version[1], json!(4.0));
    version[1] = json!(3);
    let done = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&sleep), &ParkedState(state), Wake::Timer)).unwrap();
    assert!(matches!(done, Outcome::Finished(_)), "{done:?}");
    assert_eq!(titles(&world), vec!["done"]);
}

/// A run 0.13 paused holding a `lazy` walk (`x = lazy …`, or a node entry's)
/// is refused by name: `lazy` is retired in 0.14, and nothing here runs one.
#[test]
fn a_park_holding_a_lazy_walk_is_refused_by_name() {
    let source = movement("", TICKET);
    let walk = json!({ "head": "/statements/2/body/0/value/lazy/head", "captured": {} });
    for held in [json!({ "kind": "lazyWalk", "walk": walk }), json!({ "kind": "nodePosition", "fields": {}, "edges": { "tabs": { "kind": "deferred", "walk": walk } } })] {
        let (mut world, mut parks) = (World::default(), Parks::default());
        let state = ParkedState(wire(json!({ "version": 3, "address": "s1", "bindingName": "r", "scopeChain": [{ "bindings": { "x": held } }] })));
        let refused = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
        let Outcome::Failed(failure) = refused else { panic!("{refused:?}") };
        assert_eq!(failure.message, "this run paused holding a `lazy` walk (park state 3); `lazy` is retired in 0.14, and this engine resumes no run paused holding one", "{held}");
    }
}

/// The movement's source with `functions` declared before `m`, whose body is
/// `body`.
fn movement_with(functions: &str, body: &str) -> String {
    format!("import {{ world }} from adapters\ngame = connect world\n{functions}function m(monster: <game-[:Monster]->>) {{\n{body}}}\nlisten to game-[:Monster]-> fire m\n")
}

/// The JSON host's answer for the monster's lair: one note, `note-lair`;
/// everything else as `answer` says.
fn with_lair(mut answer: impl FnMut(&str, &Json) -> Option<Json>) -> impl FnMut(&str, &Json) -> Option<Json> {
    move |label, args| {
        if label == "adapters.call" && args["method"] == json!("getRelated") {
            let identity = o(vec![("kind", json!("stable")), ("recordId", json!("note-lair")), ("data", o(vec![("Title", json!("Cave"))]))]);
            return Some(json!({ "result": l(vec![o(vec![("position", o(vec![("recordType", json!("Note")), ("identity", identity)]))])]) }));
        }
        answer(label, args)
    }
}

/// The lair note enters where `source` says, and its wait on `Comments`
/// opens there: the run parks on it, and a comment arriving resumes it. The
/// mark is taken before the lair is read, so a comment arriving during the
/// read counts.
fn the_lair_note_waits_from_before_it_was_read(source: &str) {
    assert_eq!(errors(source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let (_, key) = parks.wait_on("Comments");
    assert_eq!(key, "ticket:note-lair");
    let park = parks.wait_parks.remove(0);
    parks.arrives("Comments", &key, "comment-1", "hi");
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(source), &park.state, Wake::Arrival)).unwrap();
    assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    assert_eq!(titles(&world), vec!["comment hi"]);

    let labels = labels_of(source, with_lair(wait_answers(vec![])));
    assert_eq!(order(&labels, &["park.waits.mark", "adapters.call getRelated", "adapters.call awaitKeys", "park.waits.open", "park.sink.commitAwaitPark"]), Ok(()));
}

const WATCH: &str = "  c = await new n-[:Comments]->\n  write game-[:notes]-> { Title: \"comment ${c.Body}\" }\n";

#[test]
fn a_function_s_parameter_opens_its_wait_marked_before_the_argument_is_read() {
    let watch = format!("function watch(n: <game-[:Note]->>) {{\n{WATCH}}}\n");
    the_lair_note_waits_from_before_it_was_read(&movement_with(&watch, "  watch(only(monster-[:Lair]->) ?? fail(\"no lair\"))\n"));
}

#[test]
fn a_closure_s_parameter_opens_its_wait_marked_before_the_members_are_read() {
    the_lair_note_waits_from_before_it_was_read(&movement("", &format!("  map(monster-[:Lair]->, (n) => {{\n{WATCH}}})\n")));
}

#[test]
fn a_block_head_opens_its_landings_waits_marked_before_the_walk() {
    the_lair_note_waits_from_before_it_was_read(&movement("", &format!("  monster-[n:Lair]-> {{\n{WATCH}}}\n")));
}

/// The trigger's record waits from the mark its delivery was kept at
/// (`triggerMark`): an arrival logged before it is no answer to `await new`;
/// one logged after it is, though it landed before the run started.
#[test]
fn the_trigger_record_waits_from_the_mark_its_delivery_was_kept_at() {
    let source = movement("", "  c = await new monster-[:Taunts]->\n  write game-[:notes]-> { Title: \"taunt ${c.Body}\" }\n");
    assert_eq!(errors(&source), vec![]);
    let logged = || {
        let mut parks = Parks::default();
        parks.arrives("Taunts", "ticket:m1", "taunt-1", "before");
        parks.arrives("Taunts", "ticket:m1", "taunt-2", "after");
        parks
    };
    let (mut world, mut parks) = (World::default(), logged());
    let mut marked = input(&source);
    marked.trigger_mark = Some(1);
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &marked)));
    assert_eq!(ran.parked_address, None);
    assert_eq!(titles(&world), vec!["taunt after"]);
    assert_eq!(parks.waits[0].since, 1);

    // With no mark, the run's start is the mark: both landed before it.
    let (mut world, mut parks) = (World::default(), logged());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    assert_eq!(parks.waits[0].since, 2);
}

const REACTED: &str = "  t = write game-[:tickets]-> { Subject: monster.Name }\n  r = await t-[:Reply]->\n  x = await new r-[:Reactions]->\n  write game-[:notes]-> { Title: \"${r.Body}/${x.Body}\" }\n";

/// A reply bound off the arrival log is the reply its landing names, as a
/// listed one is: it opens its own waits, so an `await` off it works
/// whichever way it was bound.
#[test]
fn an_arrival_naming_its_record_binds_that_record_as_the_listing_would() {
    let source = movement("", REACTED);
    assert_eq!(errors(&source), vec![]);
    let reacted = |world: &mut World, parks: &mut Parks, reply: &str| {
        let (_, key) = parks.wait_on("Reactions");
        assert_eq!(key, format!("ticket:{reply}"));
        let park = parks.wait_parks.pop().unwrap();
        parks.arrives("Reactions", &key, "reaction-1", "wow");
        let resumed = block_on(resume(&mut Hosts::new().adapters(world).store(parks), &input(&source), &park.state, Wake::Arrival)).unwrap();
        assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    };

    // Listed: the reply already on the ticket.
    let (mut world, mut parks) = (World::default(), Parks::default());
    world.replies.push(("*".into(), "Already".into()));
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    reacted(&mut world, &mut parks, "reply-0");
    assert_eq!(titles(&world), vec!["Already/wow"]);

    // Arrived: the reply lands while the run waits.
    let (mut world, mut parks) = (World::default(), Parks::default());
    block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    let (_, key) = parks.wait_on("Reply");
    let park = parks.wait_parks.remove(0);
    parks.reply_arrives(&key, "reply-7", "Hi");
    let parked = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &park.state, Wake::Arrival)).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    reacted(&mut world, &mut parks, "reply-7");
    assert_eq!(titles(&world), vec!["Hi/wow"]);
}

/// Two plain awaits on one record's edge share the record's one wait, and
/// each takes the listing's first match: the second binds the same oldest
/// member as the first ("the existing match, or else the first to arrive").
#[test]
fn two_plain_awaits_on_one_edge_share_its_wait_and_bind_the_same_first_member() {
    let source = movement("", "  t = write game-[:tickets]-> { Subject: monster.Name }\n  a = await t-[:Reply]->\n  b = await t-[:Reply]->\n  write game-[:notes]-> { Title: \"${a.Body}+${b.Body}\" }\n");
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    world.replies.push(("*".into(), "First".into()));
    world.replies.push(("*".into(), "Second".into()));
    finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))));
    assert_eq!(titles(&world), vec!["First+First"]);
    assert_eq!(parks.waits.len(), 1);
}

const JOIN: &str = "  r = all(\n    () => {\n      t = write game-[:tickets]-> { Subject: monster.Name }\n      x = await t-[:Reply]->\n      return coalesce(x.Body, \"\")\n    },\n    () => { return \"fast\" },\n  )\n  write game-[:notes]-> { Title: \"${r[0]}+${r[1]}\" }\n";

#[test]
fn a_join_with_a_parked_arm_closes_when_the_arm_resumes() {
    let source = movement("", JOIN);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    assert!(world.notes.is_empty());
    assert_eq!(parks.joins.len(), 1, "the join recorded one parked arm: {:?}", parks.joins);
    assert_eq!(parks.joins[0].1, 1);
    assert_eq!(parks.exports.len(), 1, "the arm that finished left its export: {:?}", parks.exports.iter().map(|(f, e)| (f, e.branch_index)).collect::<Vec<_>>());
    let [park] = parks.wait_parks.as_slice() else { panic!("{:?}", parks.wait_parks) };
    let state = park.state.clone();
    let key = parks.waits[0].key().to_string();
    parks.reply_arrives(&key, "reply-1", "Thanks");
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
    assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    assert_eq!(titles(&world), vec!["Thanks+fast"]);
}

/// A world whose monster's lair holds three notes, `note-0` to `note-2`.
fn lair_world() -> World {
    World { lair: ["note-0", "note-1", "note-2"].map(String::from).to_vec(), ..World::default() }
}

/// The state of the park waiting on `note`'s comments, taken off the parks.
fn parked_on_note(parks: &mut Parks, note: &str) -> ParkedState {
    let key = format!("ticket:{note}");
    let wait = parks.waits.iter().find(|w| w.key.as_deref() == Some(key.as_str())).unwrap_or_else(|| panic!("no wait on {key}")).id.clone();
    let at = parks.wait_parks.iter().position(|p| p.wait_id == wait).unwrap_or_else(|| panic!("nothing parked on {key}"));
    parks.wait_parks.remove(at).state
}

/// A member that a resumed `map` starts reads the arrivals logged since the
/// op first read its members: a comment on the third note that lands while
/// the first member is parked is the third member's, though it starts two
/// resumes later.
#[test]
fn a_member_a_resumed_map_starts_waits_from_the_mark_the_op_took_before_its_first_read() {
    let source = movement("", "  map(monster-[:Lair]->, (n) => {\n    c = await new n-[:Comments]->\n    write game-[:notes]-> { Title: \"comment ${c.Body}\" }\n  }, { concurrency: 1 })\n");
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (lair_world(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    // One member at a time: only the first has started.
    assert_eq!(parks.waits.iter().map(Wait::key).collect::<Vec<_>>(), ["ticket:note-0"]);
    let mark = parks.waits[0].since;
    parks.arrives("Comments", "ticket:note-2", "comment-2", "two");
    parks.arrives("Comments", "ticket:note-0", "comment-0", "zero");
    let state = parked_on_note(&mut parks, "note-0");
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "the second member waits: {again:?}");
    parks.arrives("Comments", "ticket:note-1", "comment-1", "one");
    let state = parked_on_note(&mut parks, "note-1");
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
    assert!(matches!(resumed, Outcome::Finished(_)), "the third member took the comment logged before it started: {resumed:?}");
    assert_eq!(titles(&world), vec!["comment zero", "comment one", "comment two"]);
    let third = parks.waits.iter().find(|w| w.key.as_deref() == Some("ticket:note-2")).unwrap();
    assert_eq!(third.since, mark, "every member waits from the op's one mark");
}

/// A member whose record is deleted keeps waiting, so its op never
/// finishes: the members whose comments came are answered, and the code
/// after the op never runs. Gone as it enters (`note-1`) or while it is
/// parked (`note-2`), the same.
#[test]
fn a_deleted_record_in_a_map_member_leaves_the_map_parked() {
    let body = r#"  xs = map(monster-[:Lair]->, (n) => {
    c = await new n-[:Comments]->
    write game-[:notes]-> { Title: "comment ${c.Body}" }
    return c.Body
  }, { initialConcurrency: 3, concurrency: 3 })
  write game-[:notes]-> { Title: "done" }
"#;
    let source = movement("", body);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (lair_world(), Parks::default());
    world.gone.push("note-1".into());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    assert_eq!(parks.wait_parks.len(), 3, "every member waits on a row, note-1's opened without a key");
    assert_eq!(parks.waits.iter().filter(|w| w.key.is_none()).count(), 1, "note-1's");
    assert_eq!(parks.joins.last().map(|(_, pending)| *pending), Some(3), "every member is pending, note-1's too");
    parks.arrives("Comments", "ticket:note-0", "comment-0", "zero");
    parks.log.push(Logged { edge: "Comments".into(), key: "ticket:note-2".into(), identity: String::new(), landing: Data::Null, gone: true });
    let state = parked_on_note(&mut parks, "note-0");
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
    assert!(!matches!(again, Outcome::Failed(_)), "{again:?}");
    assert_eq!(titles(&world), vec!["comment zero"], "the op waits for its last members");
    assert_eq!(parks.joins.last().map(|(_, pending)| *pending), Some(2));
    let state = parked_on_note(&mut parks, "note-2");
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
    assert!(matches!(resumed, Outcome::Parked(_)), "{resumed:?}");
    parked_on_note(&mut parks, "note-2");
    assert_eq!(parks.joins.last().map(|(_, pending)| *pending), Some(2), "note-1's and note-2's members still pending");
    assert_eq!(titles(&world), vec!["comment zero"], "the code after the op never ran");
}

/// A race whose first arm awaits a reply on the ticket, its second a sleep;
/// what each slot held is written after it.
const RACED: &str = r#"  t = write game-[:tickets]-> { Subject: monster.Name }
  r = race(
    () => {
      a = await t-[:Reply]->
      return a.Body
    },
    () => {
      await sleep(1m)
      return "slept"
    },
  )
  write game-[:notes]-> { Title: "${coalesce(r[0], "-")}/${coalesce(r[1], "-")}" }
"#;

/// A wait whose record is deleted never settles, so a race arm on it
/// loses to a `sleep`, as a promise that never settles does. Gone before
/// the wait opened, or deleted while the race waits, the same.
#[test]
fn a_race_arm_whose_record_is_deleted_loses_to_the_sleep() {
    let source = movement("", RACED);
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    world.gone.push("*".into());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "the race waits on its sleep: {parked:?}");
    assert!(world.notes.is_empty());
    assert_eq!(parks.waits.iter().map(|w| w.key.as_deref()).collect::<Vec<_>>(), [None], "the arm's wait opened without a key");
    assert_eq!(parks.wait_parks.len(), 1, "the arm parks on it");
    let timer = parks.timers.remove(0);
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &timer.state, Wake::Timer)).unwrap();
    assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    assert_eq!(titles(&world), vec!["-/slept"]);

    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let key = parks.waits[0].key().to_string();
    parks.log.push(Logged { edge: "Reply".into(), key, identity: String::new(), landing: Data::Null, gone: true });
    let arm = parks.wait_parks.remove(0);
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &arm.state, Wake::Arrival)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "the arm parks on its wait again: {again:?}");
    assert!(world.notes.is_empty());
    let timer = parks.timers.remove(0);
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &timer.state, Wake::Timer)).unwrap();
    assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    assert_eq!(titles(&world), vec!["-/slept"]);
}

/// A function racing two arms, each awaiting a reply on the ticket it is
/// handed; the movement calls it, then writes.
const BOTH_AWAIT: &str = r#"function settle(t: <game-[:Ticket]->>) {
  r = race(
    () => {
      a = await t-[:Reply]->
      return a.Body
    },
    () => {
      b = await t-[:Reply]->
      return b.Body
    },
  )
  write game-[:notes]-> { Title: "after the race ${coalesce(r[0], "-")}" }
}
"#;

/// A race every arm of which waits on a deleted record never settles: the
/// run stays parked in it, and neither the code after the race nor the
/// caller's after the call runs. Gone as the arms first reach their waits,
/// or deleted while they are parked, the same.
#[test]
fn a_race_every_arm_of_which_waits_on_a_deleted_record_stays_parked() {
    let source = movement_with(BOTH_AWAIT, "  t = write game-[:tickets]-> { Subject: monster.Name }\n  settle(t)\n  write game-[:notes]-> { Title: \"after the call\" }\n");
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    world.gone.push("*".into());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    assert_eq!(parks.waits.iter().map(|w| w.key.as_deref()).collect::<Vec<_>>(), [None], "the ticket's one wait opened without a key");
    assert_eq!(parks.wait_parks.len(), 2, "both arms park on it");
    assert_eq!(titles(&world), Vec::<&str>::new());

    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    assert_eq!(parks.wait_parks.len(), 2, "both arms wait on the ticket's one wait");
    let key = parks.waits[0].key().to_string();
    parks.log.push(Logged { edge: "Reply".into(), key, identity: String::new(), landing: Data::Null, gone: true });
    for _ in 0..2 {
        let arm = parks.wait_parks.remove(0);
        let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &arm.state, Wake::Arrival)).unwrap();
        assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
    }
    assert_eq!(parks.wait_parks.len(), 2, "both arms parked on the wait again");
    assert_eq!(titles(&world), Vec::<&str>::new());
}

/// A reply bound off the arrival log is the record its landing names: a
/// write off it updates that record.
#[test]
fn a_write_off_a_record_that_arrived_updates_the_record_its_landing_names() {
    let source = movement("", "  t = write game-[:tickets]-> { Subject: monster.Name }\n  r = await t-[:Reply]->\n  write r { Body: \"seen\" }\n");
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let (_, key) = parks.wait_on("Reply");
    let park = parks.wait_parks.remove(0);
    parks.reply_arrives(&key, "reply-7", "Hi");
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &park.state, Wake::Arrival)).unwrap();
    assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    let updates: Vec<&Data> = world.calls.iter().filter(|(method, _)| method == "updateRecord").map(|(_, args)| args).collect();
    assert_eq!(updates.len(), 1, "{:?}", world.calls.iter().map(|(m, _)| m).collect::<Vec<_>>());
    assert_eq!(updates[0].get("externalId").and_then(Data::as_text), Some("reply-7"));
    assert_eq!(updates[0].get("recordType").and_then(Data::as_text), Some("Reply"));
    assert_eq!(updates[0].get("fields").and_then(|f| f.get("Body")).and_then(Data::as_text), Some("seen"));
    assert!(world.calls.iter().all(|(method, args)| method != "createRecord" || args.get("recordType").and_then(Data::as_text) != Some("Reply")));
}

/// A timer wake steps past a `sleep` but re-tests an `until`'s condition:
/// the state says which it is parked on.
#[test]
fn a_timer_wake_retests_an_until_and_steps_past_a_sleep() {
    let until = movement("", "  await until(monster.Name == \"Wyrm\", { every: 15m })\n  write game-[:notes]-> { Title: \"done\" }\n");
    assert_eq!(errors(&until), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&until))).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let timer = parks.timers.remove(0);
    assert_eq!(timer.wake_at, "2026-03-12T12:15:00.000Z");
    assert!(timer.state.is_until());
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&until), &timer.state, Wake::Timer)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "the condition is still false: {again:?}");
    assert_eq!(parks.timers.len(), 1);
    assert!(world.notes.is_empty());

    let sleep = movement("", "  await sleep(1h)\n  write game-[:notes]-> { Title: \"done\" }\n");
    block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&sleep))).unwrap();
    let timer = parks.timers.pop().unwrap();
    assert!(!timer.state.is_until());
    let done = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&sleep), &timer.state, Wake::Timer)).unwrap();
    assert!(matches!(done, Outcome::Finished(_)), "{done:?}");
    assert_eq!(titles(&world), vec!["done"]);
}

/// A model whose every call takes `ms` of the test clock to answer.
struct Slow {
    time: Time,
    ms: u64,
    started_at: Vec<u64>,
}

impl Models for Slow {
    fn call(&mut self, call: ModelCall) -> HostFuture<ModelReply> {
        self.started_at.push(self.time.now_ms());
        let blocks = call.blocks;
        // The one content item each arm hands in, answered as the line.
        let asked = serde_json::to_string(&blocks).unwrap_or_default();
        let line = ["alpha", "beta"].into_iter().find(|word| asked.contains(word)).unwrap_or("none");
        let landed = self.time.sleep(self.ms);
        Box::pin(async move {
            landed.await;
            let reply = json!({ "record": { "Line": { "value": line, "evidence": { "item": 0, "quote": line } } } });
            Ok(ModelReply { parsed_json: Data::from(reply), raw_text: None, cost: Vec::new() })
        })
    }
}

/// The arms of an `all(...)` ask at once, so two 100 ms calls take 100 ms,
/// not 200: the second is started before the first has answered.
#[test]
fn the_arms_of_an_all_are_served_at_once() {
    let source = movement(REPLY, "  r = all(\n    () => { return extractOne([\"alpha\"], Reply)?.Line },\n    () => { return extractOne([\"beta\"], Reply)?.Line },\n  )\n  write game-[:notes]-> { Title: \"${r[0] ?? \"\"}+${r[1] ?? \"\"}\" }\n");
    assert_eq!(errors(&source), vec![]);
    let time = Time::default();
    let (mut world, mut model) = (World::default(), Slow { time: time.clone(), ms: 100, started_at: Vec::new() });
    let outcome = time.block_on(run(&mut Hosts::new().adapters(&mut world).models(&mut model), &input(&source)));
    finished(outcome);
    assert_eq!(titles(&world), vec!["alpha+beta"]);
    assert_eq!(model.started_at, vec![0, 0], "both calls started before either answered");
    assert_eq!(time.now_ms(), 100);
}

/// A run built from an arrival, as an embedder hands one over: its
/// parameter binds the landing, and its writes are stamped with when the
/// arrival happened at its provider.
#[test]
fn a_run_built_from_an_arrival_reads_its_landing() {
    let source = movement("", "  write game-[:notes]-> { Title: \"${monster.Name} by ${monster.Name}\" }\n");
    assert_eq!(errors(&source), vec![]);
    let arrival = Arrival::new("world", "Monster", Landing::new("Monster", Data::map([("Name", Data::text("Dragon"))])).id("m1"))
        .occurred_at("2026-03-01T09:00:00+00:00");
    let input = RunInput::new(source, arrival, NOW).function("m").catalog(Catalog::from_json(CATALOG).unwrap());
    let mut world = World::default();
    finished(block_on(run(&mut Hosts::new().adapters(&mut world), &input)));
    assert_eq!(titles(&world), vec!["Dragon by Dragon"]);
    let created = world.calls.iter().find(|(method, _)| method == "createRecord").map(|(_, args)| args).expect("a note written");
    let stamped = created.get("mutationContext").and_then(|context| context.get("occurredAt")).and_then(Data::as_text);
    assert_eq!(stamped, Some("2026-03-01T09:00:00.000Z"), "stamped with when it happened, not the run's now");
}

/// A source that does not parse is one problem, at the line and column the
/// parser stopped at, as any other problem is.
#[test]
fn a_source_that_does_not_parse_is_refused_at_its_line_and_column() {
    let source = movement("", "  x = \n  write game-[:notes]-> { Title: \"t\" }\n");
    let problems = errors(&source);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let refused = &problems[0];
    assert_eq!(refused.code, "MOV_PARSE");
    assert!(refused.message.contains(&format!("at line {}, column {}", refused.line, refused.column)), "{refused:?}");
    assert_eq!((refused.line, refused.column), (4, 7), "{refused:?}");
}

// ── step recording ──

/// JSON as a test writes it: a whole number is an integer, as `json!` reads
/// one, whatever float the trace carried it as.
fn as_written(value: Json) -> Json {
    match value {
        Json::Number(n) if n.as_f64().is_some_and(|f| f.fract() == 0.0 && f.abs() < 9.0e15) && !n.is_i64() && !n.is_u64() => json!(n.as_f64().unwrap() as i64),
        Json::Array(items) => Json::Array(items.into_iter().map(as_written).collect()),
        Json::Object(map) => Json::Object(map.into_iter().map(|(k, v)| (k, as_written(v))).collect()),
        other => other,
    }
}

/// The trace `source` appends, recorded as `recording` asks (none: no
/// option), with a model answering `reply`, and how many appends it took.
fn traced_counted(source: &str, recording: Option<Recording>, reply: Json) -> (Vec<Json>, usize) {
    let mut asked = input(source);
    asked.recording = recording;
    traced_run(&asked, World::default(), reply)
}

/// The trace `asked` appends against `world`, with a model answering
/// `reply`, and how many appends it took.
fn traced_run(asked: &RunInput, mut world: World, reply: Json) -> (Vec<Json>, usize) {
    assert_eq!(errors(&asked.source), vec![]);
    let (mut model, mut traced) = (Model { reply: Data::from(reply), calls: Vec::new() }, Traced::default());
    let mut library = Library { read: Vec::new(), rendered: Vec::new() };
    finished(block_on(run(&mut Hosts::new().adapters(&mut world).models(&mut model).files(&mut library).trace(&mut traced), asked)));
    (traced.0.iter().map(|entry| as_written(entry.to_json())).collect(), traced.1)
}

fn traced_asking(source: &str, recording: impl Into<Option<Recording>>, reply: Json) -> Vec<Json> {
    traced_counted(source, recording.into(), reply).0
}

fn traced_with(source: &str, recording: impl Into<Option<Recording>>) -> (Vec<Json>, usize) {
    traced_counted(source, recording.into(), Json::Null)
}

const SLAIN: &str = "  if (monster.Name == \"Dragon\") {\n    write game-[:notes]-> { Title: \"slain\" }\n  }\n";

#[test]
fn a_recorded_run_places_each_entry_at_its_file_line_and_address() {
    let source = movement("", SLAIN);
    let (json, _) = traced_with(&source, Recording::places());
    let file = crate::recording::file_hash(&source);
    assert_eq!(json[0], json!({"kind": "recording", "traceVersion": 2, "level": "places", "files": [{"file": file, "path": null}]}));
    assert!(json.contains(&json!({"kind": "gate", "outcome": true, "address": "s0", "place": {"file": file, "line": 4, "col": 7}})), "{json:#?}");
    let statements: Vec<(String, u64)> =
        json.iter().filter(|e| e["kind"] == "statement").map(|e| (e["address"].as_str().unwrap().into(), e["place"]["line"].as_u64().unwrap())).collect();
    assert_eq!(statements, vec![("s0".into(), 4), ("s0.b0.s0".into(), 5)]);
}

const DESCRIBED: &str = "  line = extractOne([monster.Name], Reply)?.Line\n";

fn described() -> Json {
    json!({ "record": { "Line": { "value": "x", "evidence": { "item": 0, "quote": "x" } } } })
}

#[test]
fn an_absent_option_is_todays_trace_and_its_requests() {
    let (json, appends) = traced_with(&movement("", SLAIN), None);
    assert_eq!(json, vec![json!({"kind": "gate", "outcome": true})]);
    assert_eq!(appends, 1);
    let json = traced_asking(&movement(REPLY, DESCRIBED), None, described());
    assert_eq!(json, vec![json!({"kind": "extraction", "form": "call", "node": "Reply", "tier": null, "model": "sonnet", "effort": "low", "durationMs": 0, "inputChars": 31, "inputs": [{"chars": 31, "classification": "item 0 (text)"}], "cache": {"breakpoints": [0], "sharedItems": 0}, "emissions": {"Reply": 1}, "entities": {"Reply": [{"fields": {"Line": "x"}}]}})]);
}

#[test]
fn level_none_keeps_todays_kinds_without_their_data() {
    let source = movement(REPLY, DESCRIBED);
    let json = traced_asking(&source, Recording::none(), described());
    let without_data = json!({"kind": "extraction", "form": "call", "node": "Reply", "tier": null, "model": "sonnet", "effort": "low", "durationMs": 0, "inputChars": 31, "inputs": [{"chars": 31, "classification": "item 0 (text)"}], "cache": {"breakpoints": [0], "sharedItems": 0}, "emissions": {"Reply": 1}});
    assert_eq!(json, vec![without_data.clone()]);
    let (json, appends) = traced_with(&movement("", SLAIN), Recording::none());
    assert_eq!(json, vec![json!({"kind": "gate", "outcome": true})]);
    assert_eq!(appends, 1);
    let json = traced_asking(&source, Recording::places(), described());
    let extraction: Vec<Json> = json.into_iter().filter(|e| e["kind"] == "extraction").collect();
    let file = crate::recording::file_hash(&source);
    let mut placed = without_data;
    placed["address"] = json!("s0");
    placed["place"] = json!({"file": file, "line": 7, "col": 3});
    assert_eq!(extraction, vec![placed]);
}

#[test]
fn new_entries_alone_ask_for_no_hand_over_until_the_segment_closes() {
    let source = movement("", "  a = 1\n  b = 2\n");
    assert_eq!(traced_with(&source, None).1, 0);
    assert_eq!(traced_with(&source, Recording::none()).1, 0);
    let (json, appends) = traced_with(&source, Recording::places());
    assert_eq!(appends, 1);
    assert_eq!(json[0]["kind"], "recording");
    let addresses: Vec<&str> = json.iter().filter(|e| e["kind"] == "statement").map(|e| e["address"].as_str().unwrap()).collect();
    assert_eq!(addresses, vec!["s0", "s1"]);
}

#[test]
fn a_call_is_entered_with_its_arguments_and_left_with_its_result() {
    let greet = "function greet(name: <text>) {\n  return \"hi ${name}\"\n}\n";
    let source = movement(greet, "  line = greet(monster.Name)\n");
    let file = crate::recording::file_hash(&source);
    let at = |line, col| json!({"file": file, "line": line, "col": col});
    let (json, _) = traced_with(&source, Recording::values());
    let steps: Vec<Json> = json.into_iter().filter(|e| e["kind"] != "recording").collect();
    assert_eq!(
        steps,
        vec![
            json!({"kind": "call", "callee": "m", "frame": "", "args": {"monster": {"value": {"Name": "Dragon", "Slayer": "Ada"}}}}),
            json!({"kind": "statement", "address": "s0", "place": at(7, 3)}),
            json!({"kind": "call", "callee": "greet", "frame": "s0.c0", "args": {"name": {"value": "Dragon"}}, "address": "s0", "place": at(7, 3)}),
            json!({"kind": "statement", "address": "s0.c0.s0", "place": at(3, 3)}),
            json!({"kind": "return", "callee": "greet", "frame": "s0.c0", "value": {"value": "hi Dragon"}, "address": "s0", "place": at(7, 3)}),
            json!({"kind": "assign", "name": "line", "value": {"value": "hi Dragon"}, "address": "s0", "place": at(7, 3)}),
        ]
    );
    let (json, _) = traced_with(&source, Recording::places());
    let steps: Vec<Json> = json.into_iter().filter(|e| e["kind"] != "recording").collect();
    assert_eq!(
        steps,
        vec![
            json!({"kind": "statement", "address": "s0", "place": at(7, 3)}),
            json!({"kind": "call", "callee": "greet", "frame": "s0.c0", "address": "s0", "place": at(7, 3)}),
            json!({"kind": "statement", "address": "s0.c0.s0", "place": at(3, 3)}),
            json!({"kind": "return", "callee": "greet", "frame": "s0.c0", "address": "s0", "place": at(7, 3)}),
            json!({"kind": "assign", "name": "line", "address": "s0", "place": at(7, 3)}),
        ]
    );
}

#[test]
fn a_huge_list_value_is_cut_to_twenty_items_and_its_texts_to_their_cap() {
    let source = movement("", "  names = map(monster-[:Lair]->, (n) => monster.Name)\n");
    let event = Event::new("world", Data::map([("Name", Data::text("x".repeat(3000))), ("Slayer", Data::text("Ada"))])).of_type("monster.slain").about("Monster", "m1");
    let asked = RunInput::new(&source, event, NOW).function("m").catalog(Catalog::from_json(CATALOG).unwrap()).recording(Recording::values());
    let world = World { lair: (0..500).map(|i| format!("note-{i}")).collect(), ..World::default() };
    let (json, _) = traced_run(&asked, world, Json::Null);
    let assigned: Vec<&Json> = json.iter().filter(|e| e["kind"] == "assign" && e["name"] == "names").collect();
    assert_eq!(assigned.len(), 1);
    let value = &assigned[0]["value"];
    assert_eq!(value["value"], json!(vec!["x".repeat(2000); 20]));
    let mut cuts = vec![json!({"at": "", "items": 500})];
    cuts.extend((0..20).map(|i| json!({"at": format!("/{i}"), "chars": 3000})));
    assert_eq!(value["cuts"], json!(cuts));
}

#[test]
fn a_walk_of_ten_thousand_landings_records_twenty_iterations() {
    let source = movement("", "  monster-[n:Lair]-> {\n    t = n.Title\n  }\n");
    let asked = input(&source).recording(Recording::values());
    let world = World { lair: (0..10_000).map(|i| format!("note-{i}")).collect(), ..World::default() };
    let (json, _) = traced_run(&asked, world, Json::Null);
    let block = json.iter().find(|e| e["kind"] == "block").unwrap();
    assert_eq!((&block["positions"], &block["recorded"]), (&json!(10_000), &json!(20)));
    assert_eq!(block["landed"].as_array().map(Vec::len), Some(20));
    let assigned = |name: &str| -> Vec<String> { json.iter().filter(|e| e["kind"] == "assign" && e["name"] == name).map(|e| e["address"].as_str().unwrap().to_string()).collect() };
    assert_eq!(assigned("n"), (0..20).map(|i| format!("s0.i{i}")).collect::<Vec<_>>());
    assert_eq!(assigned("t"), (0..20).map(|i| format!("s0.i{i}.s0")).collect::<Vec<_>>());
    assert!(json.len() < 100, "{}", json.len());
}

/// The trace of `source` with its plugins answering `reply`, recorded as
/// `recording` asks.
fn traced_plugin(source: &str, recording: Recording, reply: PluginReply) -> Vec<Json> {
    assert_eq!(errors(source), vec![]);
    let (mut world, mut traced) = (World::default(), Traced::default());
    let asked = input(source).recording(recording);
    finished(block_on(run(&mut Hosts::new().adapters(&mut world).modules(&mut Answers(reply)).trace(&mut traced), &asked)));
    traced.0.iter().map(|entry| as_written(entry.to_json())).collect()
}

#[test]
fn a_gate_records_the_names_its_condition_read() {
    let weighed = movement("import { weigh } from plugins\n", WEIGHED);
    let number = || PluginReply { data: Some(Data::map([("value", Data::Number(0.8))])), ..PluginReply::default() };
    let json = traced_plugin(&weighed, Recording::values(), number());
    let gate = json.iter().find(|e| e["kind"] == "gate").unwrap();
    assert_eq!((&gate["outcome"], &gate["reads"]), (&json!(true), &json!({"p": {"value": 0.8}})));
    let plugin = json.iter().find(|e| e["kind"] == "plugin").unwrap();
    assert_eq!((&plugin["args"], &plugin["result"]), (&json!({"q": {"value": "Dragon"}}), &json!({"value": 0.8})));
    let json = traced_plugin(&weighed, Recording::places(), number());
    let gate = json.iter().find(|e| e["kind"] == "gate").unwrap();
    let plugin = json.iter().find(|e| e["kind"] == "plugin").unwrap();
    assert_eq!((gate.get("reads"), plugin.get("args"), plugin.get("result")), (None, None, None));
}

#[test]
fn a_write_is_traced_with_its_outcome_and_modes_and_its_values_only_at_the_values_level() {
    let source = movement("", "  write game-[:notes]-> { Title?: monster.Name }\n");
    let file = crate::recording::file_hash(&source);
    let writes = |recording: Recording| -> Vec<Json> { traced_with(&source, recording).0.into_iter().filter(|e| e["kind"] == "write").collect() };
    let placed = json!({"kind": "write", "outcome": "landed", "writeIndex": 0, "modes": {"Title": "fill"}, "address": "s0", "place": {"file": file, "line": 4, "col": 3}});
    assert_eq!(writes(Recording::places()), vec![placed.clone()]);
    let mut valued = placed;
    valued["values"] = json!({"value": {"Title": "Dragon"}});
    assert_eq!(writes(Recording::values()), vec![valued]);
}

/// The trace of a run that fails, and its failure's code.
fn traced_failing(source: &str, recording: Recording) -> Vec<Json> {
    assert_eq!(errors(source), vec![]);
    let (mut world, mut traced) = (World::default(), Traced::default());
    let outcome = block_on(run(&mut Hosts::new().adapters(&mut world).trace(&mut traced), &input(source).recording(recording))).unwrap();
    assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
    traced.0.iter().map(|entry| as_written(entry.to_json())).collect()
}

#[test]
fn a_failure_is_placed_once_at_the_innermost_statement() {
    let source = movement("function f(name: <text>) {\n  fail(\"no plan for ${name}\")\n}\n", "  f(monster.Name)\n");
    let file = crate::recording::file_hash(&source);
    let failures = |recording: Recording| -> Vec<Json> { traced_failing(&source, recording).into_iter().filter(|e| e["kind"] == "failure").collect() };
    let placed = json!({"kind": "failure", "code": "MOVENG_ERROR", "address": "s0.c0.s0", "place": {"file": file, "line": 3, "col": 3}});
    assert_eq!(failures(Recording::places()), vec![placed.clone()]);
    let mut valued = placed;
    valued["message"] = json!({"value": "no plan for Dragon"});
    assert_eq!(failures(Recording::values()), vec![valued]);
}

/// What a run drew, carried out as its failure's text.
fn drawn(input: &RunInput) -> String {
    let mut world = World::default();
    match block_on(run(&mut Hosts::new().adapters(&mut world), input)).unwrap() {
        Outcome::Failed(failure) => failure.message,
        other => panic!("not failed: {other:?}"),
    }
}

#[test]
fn an_embedded_run_draws_from_a_fresh_seed_or_the_one_it_is_given() {
    let source = movement("", "  fail(\"${Number.random(1000000000)}\")\n");
    assert_eq!(errors(&source), vec![]);
    let fresh = (drawn(&input(&source)), drawn(&input(&source)));
    assert!(fresh.0.parse::<f64>().is_ok(), "a run with no seed given draws: {}", fresh.0);
    assert_ne!(fresh.0, fresh.1, "each run draws from a fresh seed");
    let seeded = || input(&source).seed(42);
    assert_eq!(drawn(&seeded()), drawn(&seeded()), "one seed, one draw");
    assert_ne!(drawn(&seeded()), drawn(&input(&source).seed(43)));
}

/// What the fired function's entry spends of the value budget: its
/// argument, the event's fields.
const ENTERED_WITH: usize = r#"{"Name":"Dragon","Slayer":"Ada"}"#.len();

#[test]
fn a_run_past_its_value_budget_records_places_and_counts_the_steps_left_out() {
    let body: String = (0..8).map(|n| format!("  a{n} = monster.Name\n")).collect();
    let (json, _) = traced_with(&movement("", &body), Recording { max_value_bytes: ENTERED_WITH + 40, ..Recording::values() });
    let assigned: Vec<&Json> = json.iter().filter(|e| e["kind"] == "assign").collect();
    assert_eq!(assigned.len(), 8);
    for (n, entry) in assigned.iter().enumerate() {
        assert_eq!(entry["address"], json!(format!("s{n}")));
        assert!(entry["place"].is_object());
        let expected = if n < 5 { Some(&json!({"value": "Dragon"})) } else { None };
        assert_eq!(entry.get("value"), expected, "a{n}");
    }
    assert_eq!(json.last(), Some(&json!({"kind": "values_left_out", "steps": 3})));
}

/// A park is not a condition: recorded, it is a `parked` entry at the wait's
/// line; with no recording option, or at `none`, it stays the `gate` the
/// trace always carried there.
#[test]
fn a_park_is_recorded_as_a_wait_and_not_as_a_false_condition() {
    let source = movement("", "  await sleep(1h)\n  write game-[:notes]-> { Title: \"done\" }\n");
    let parked_trace = |recording: Option<Recording>| {
        let mut asked = input(&source);
        asked.recording = recording;
        let (mut world, mut parks, mut traced) = (World::default(), Parks::default(), Traced::default());
        let outcome = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).trace(&mut traced), &asked)).unwrap();
        assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
        traced.0.iter().map(|entry| as_written(entry.to_json())).collect::<Vec<Json>>()
    };
    let file = crate::recording::file_hash(&source);
    for recording in [Recording::places(), Recording::values()] {
        let json = parked_trace(Some(recording));
        assert!(json.iter().all(|e| e["kind"] != "gate"), "{json:#?}");
        let parked: Vec<&Json> = json.iter().filter(|e| e["kind"] == "parked").collect();
        assert_eq!(parked, [&json!({"kind": "parked", "address": "s0", "place": {"file": file, "line": 4, "col": 3}})]);
    }
    for recording in [None, Some(Recording::none())] {
        let json = parked_trace(recording);
        assert_eq!(json, vec![json!({"kind": "gate", "outcome": false})]);
    }
}

/// A `write` entry names its record's position in the segment's `writes`,
/// the same number a write's provenance cites; a write that stored no
/// record (a failed one) names none, and takes no number from the next.
#[test]
fn a_write_entry_names_the_stored_write_it_produced() {
    let source = movement("", "  write game-[:notes]-> { Title: \"first\" }\n  write game-[:notes]-> { Title: \"second\" }\n");
    let (mut world, mut traced) = (World::default(), Traced::default());
    assert_eq!(errors(&source), vec![]);
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).trace(&mut traced), &input(&source).recording(Recording::places()))));
    let indices: Vec<Json> = traced.0.iter().map(|e| as_written(e.to_json())).filter(|e| e["kind"] == "write").map(|e| e["writeIndex"].clone()).collect();
    assert_eq!(indices, vec![json!(0), json!(1)]);
    let landed: Vec<&str> = world.notes.iter().map(|(id, _)| id.as_str()).collect();
    let stored: Vec<&str> = ran.writes.iter().filter_map(|w| w.get("externalId").and_then(Data::as_text)).collect();
    assert_eq!(stored, landed);
    // With no recording option the entry is as it was.
    let (json, _) = traced_with(&source, None);
    assert!(json.iter().all(|e| e.get("writeIndex").is_none()), "{json:#?}");

    let source = movement("", "  write game-[:notes]-> { Title: \"first\" }\n  write game-[:notes]-> { Title: \"second\" }\n  write game-[:notes]-> { Title: \"third\" }\n");
    let mut world = World { refused: vec!["second".into()], ..World::default() };
    let mut traced = Traced::default();
    assert_eq!(errors(&source), vec![]);
    let outcome = block_on(run(&mut Hosts::new().adapters(&mut world).trace(&mut traced), &input(&source).recording(Recording::places()))).unwrap();
    assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
    let writes: Vec<Json> = traced.0.iter().map(|e| as_written(e.to_json())).filter(|e| e["kind"] == "write").collect();
    let seen: Vec<(Json, Option<Json>)> = writes.iter().map(|e| (e["outcome"].clone(), e.get("writeIndex").cloned())).collect();
    assert_eq!(seen, vec![(json!("landed"), Some(json!(0))), (json!("failed"), None)]);
}

/// A resumed segment's `writes` start again at 0, and so do the `write`
/// entries of its trace: the index is into the segment's own list.
#[test]
fn a_write_entry_after_a_park_indexes_the_resumed_segments_own_writes() {
    let source = movement("", "  write game-[:notes]-> { Title: \"before\" }\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"after\" }\n");
    assert_eq!(errors(&source), vec![]);
    let asked = input(&source).recording(Recording::places());
    let (mut world, mut parks, mut first) = (World::default(), Parks::default(), Traced::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).trace(&mut first), &asked)).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let timer = parks.timers.remove(0);
    let mut second = Traced::default();
    let done = finished(block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks).trace(&mut second), &asked, &timer.state, Wake::Timer)));
    let indices = |traced: &Traced| -> Vec<Json> { traced.0.iter().map(|e| as_written(e.to_json())).filter(|e| e["kind"] == "write").map(|e| e["writeIndex"].clone()).collect() };
    assert_eq!(indices(&first), vec![json!(0)]);
    assert_eq!(indices(&second), vec![json!(0)]);
    let after = world.notes.iter().find(|(_, title)| title == "after").map(|(id, _)| id.as_str());
    let stored: Vec<&str> = done.writes.iter().filter_map(|w| w.get("externalId").and_then(Data::as_text)).collect();
    assert_eq!((stored.len(), stored.first().copied()), (1, after));
}

#[test]
fn the_value_budget_is_the_runs_and_survives_a_park() {
    let source = movement("", "  a = monster.Name\n  await sleep(1h)\n  b = monster.Name\n  c = monster.Name\n");
    assert_eq!(errors(&source), vec![]);
    let asked = input(&source).recording(Recording { max_value_bytes: ENTERED_WITH + 16, ..Recording::values() });
    let (mut world, mut parks, mut first) = (World::default(), Parks::default(), Traced::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).trace(&mut first), &asked)).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let first: Vec<Json> = first.0.iter().map(|e| as_written(e.to_json())).collect();
    assert!(first.iter().all(|e| e["kind"] != "values_left_out"), "{first:#?}");
    let timer = parks.timers.remove(0);
    let mut second = Traced::default();
    let done = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks).trace(&mut second), &asked, &timer.state, Wake::Timer)).unwrap();
    assert!(matches!(done, Outcome::Finished(_)), "{done:?}");
    let second: Vec<Json> = second.0.iter().map(|e| as_written(e.to_json())).collect();
    assert_eq!(second[0]["kind"], "recording");
    let value_of = |name: &str| second.iter().find(|e| e["kind"] == "assign" && e["name"] == name).and_then(|e| e.get("value")).cloned();
    assert_eq!(value_of("b"), Some(json!({"value": "Dragon"})));
    assert_eq!(value_of("c"), None);
    assert_eq!(second.last(), Some(&json!({"kind": "values_left_out", "steps": 1})));
}

#[test]
fn below_the_values_level_no_event_or_record_data_reaches_the_trace() {
    let event = Event::new(
        "world",
        Data::map([
            ("Name", Data::text("Dragon")),
            ("Slayer", Data::text("Ada")),
            ("Scroll", Data::File(FileRef::made(1, FileDescriptor { name: Some("scroll.txt".into()), content_type: Some("text/plain".into()), size: Some(12.0), handle: Some("blob-1".into()) }))),
        ]),
    )
    .of_type("monster.slain")
    .about("Monster", "m1");
    let shape = "node Person: \"each person named\" { name: <text> \"their name\" }";
    let field = |value: &str| json!({ "value": value, "evidence": { "item": 0, "quote": value } });
    let programs: Vec<(String, Json, Vec<&str>)> = vec![
        (
            "  t = monster.Name\n  if (t == \"Dragon\") {\n    write game-[:notes]-> { Title: t }\n  }\n  monster-[n:Lair]-> {\n    u = n.Title\n  }\n".to_string(),
            Json::Null,
            vec!["Dragon", "Cave"],
        ),
        (
            format!("  people = extract([monster.Name, monster.Slayer], {shape})\n  map(people, (p) => {{ write game-[:notes]-> {{ Title: p.name }} }})\n"),
            json!({ "records": [{ "name": field("Dragon") }, { "name": field("Ada") }] }),
            vec!["Dragon", "Ada"],
        ),
        ("  text = File.read(monster.Scroll)\n".to_string(), Json::Null, vec!["scroll.txt"]),
    ];
    let sentinels = ["Dragon", "Ada", "Cave", "scroll.txt"];
    for (body, reply, own) in programs {
        let source = movement("", &body);
        for recording in [Recording::none(), Recording::places(), Recording::values()] {
            let level = recording.level;
            let asked = RunInput::new(&source, event.clone(), NOW).function("m").catalog(Catalog::from_json(CATALOG).unwrap()).recording(recording);
            let (json, _) = traced_run(&asked, World::default(), reply.clone());
            let text = serde_json::to_string(&json).unwrap();
            if level == RecordingLevel::Values {
                for sentinel in &own {
                    assert!(text.contains(sentinel), "{sentinel} at values in {body}: {text}");
                }
            } else {
                for sentinel in sentinels {
                    assert!(!text.contains(sentinel), "{sentinel} at {level:?} in {body}: {text}");
                }
            }
        }
    }
}

#[test]
fn parallel_arms_keep_their_own_addresses_and_splice_in_arm_order() {
    let source = movement("function f(x: <text>) {\n  return x\n}\n", "  r = all(() => {\n    a = f(monster.Name)\n  }, () => {\n    b = f(monster.Slayer)\n  })\n");
    let (json, _) = traced_with(&source, Recording::places());
    let addressed: Vec<&str> = json.iter().filter_map(|e| e["address"].as_str()).collect();
    let last_first = addressed.iter().rposition(|a| a.starts_with("s0.b0."));
    let first_second = addressed.iter().position(|a| a.starts_with("s0.b1."));
    assert!(matches!((last_first, first_second), (Some(last), Some(first)) if last < first), "{addressed:?}");
    let frames: Vec<&str> = json.iter().filter(|e| e["kind"] == "call" && e["frame"] != "").map(|e| e["frame"].as_str().unwrap()).collect();
    assert_eq!(frames.len(), 2, "{json:#?}");
    assert!(frames[0].starts_with("s0.b0.") && frames[1].starts_with("s0.b1."), "{frames:?}");
    let assigned = |name: &str| json.iter().find(|e| e["kind"] == "assign" && e["name"] == name).and_then(|e| e["address"].as_str()).unwrap().to_string();
    assert!(assigned("a").starts_with("s0.b0.") && assigned("b").starts_with("s0.b1."), "{json:#?}");
}

/// The function a listen fires is entered on the trace as a call is, its
/// frame the run's own body (`""`), with its argument at `values`: no call
/// statement enters it, so nothing else names what it was handed.
#[test]
fn a_fired_function_is_entered_with_its_argument() {
    let source = movement("", "  a = 1\n");
    let entered = |recording: Option<Recording>| -> Vec<Json> { traced_with(&source, recording).0.into_iter().filter(|e| e["kind"] == "call").collect() };
    assert_eq!(entered(Some(Recording::values())), vec![json!({"kind": "call", "callee": "m", "frame": "", "args": {"monster": {"value": {"Name": "Dragon", "Slayer": "Ada"}}}})]);
    assert_eq!(entered(Some(Recording::places())), Vec::<Json>::new());
    assert_eq!(entered(Some(Recording::none())), Vec::<Json>::new());
    assert_eq!(entered(None), Vec::<Json>::new());
    // Entered once, before its first statement.
    let (json, _) = traced_with(&source, Recording::values());
    let kinds: Vec<&str> = json.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["recording", "call", "statement", "assign"]);
}

/// A block's alias is bound on the trace at each iteration it records: an
/// `assign` at the iteration's address, at the block's place, before the
/// iteration's statements, with its value: at `values` only.
#[test]
fn a_block_s_alias_is_bound_on_the_trace_at_each_iteration() {
    let source = movement("", "  monster-[n:Lair]-> {\n    t = n.Title\n  }\n");
    let file = crate::recording::file_hash(&source);
    let world = || World { lair: vec!["note-1".into(), "note-2".into()], ..World::default() };
    let (json, _) = traced_run(&input(&source).recording(Recording::values()), world(), Json::Null);
    let steps: Vec<(String, String)> = json
        .iter()
        .filter(|e| matches!(e["kind"].as_str(), Some("assign" | "statement")))
        .map(|e| (e["address"].as_str().unwrap().into(), e["name"].as_str().unwrap_or("-").into()))
        .collect();
    let step = |address: &str, name: &str| (address.to_string(), name.to_string());
    assert_eq!(steps, vec![step("s0", "-"), step("s0.i0", "n"), step("s0.i0.s0", "-"), step("s0.i0.s0", "t"), step("s0.i1", "n"), step("s0.i1.s0", "-"), step("s0.i1.s0", "t")]);
    let bound: Vec<&Json> = json.iter().filter(|e| e["kind"] == "assign" && e["name"] == "n").collect();
    assert_eq!(bound[0], &json!({"kind": "assign", "name": "n", "value": {"value": {"Title": "Cave"}}, "address": "s0.i0", "place": {"file": file, "line": 4, "col": 3}}));
    for below in [Recording::places(), Recording::none()] {
        let (json, _) = traced_run(&input(&source).recording(below), world(), Json::Null);
        assert!(json.iter().all(|e| e["name"] != "n"), "{json:#?}");
    }
}

/// A record of a connected system has no plain form the run can build (its
/// fields are read one at a time through its system), so it is recorded as
/// the fields the run holds for it: the event, read by a gate, and the
/// records a block landed on.
#[test]
fn a_system_record_is_recorded_as_the_fields_the_run_holds() {
    let (json, _) = traced_with(&movement("", SLAIN), Recording::values());
    let gate = json.iter().find(|e| e["kind"] == "gate").unwrap();
    assert_eq!(gate["reads"], json!({"monster": {"value": {"Name": "Dragon", "Slayer": "Ada"}}}));
    let source = movement("", "  monster-[n:Lair]-> {\n    t = n.Title\n  }\n");
    let (json, _) = traced_run(&input(&source).recording(Recording::values()), World::default(), Json::Null);
    let block = json.iter().find(|e| e["kind"] == "block").unwrap();
    assert_eq!(block["landed"], json!([{"value": {"Title": "Cave"}}]));
}

/// The event is recorded as the fields its type declares: a key its system
/// sent that the program cannot read (an `id`, a `token`) is never on the
/// trace, as the fired function's argument or as a gate read it.
#[test]
fn a_system_record_s_undeclared_keys_are_never_recorded() {
    let source = movement("", SLAIN);
    let event = Event::new("world", Data::map([("Name", Data::text("Dragon")), ("id", Data::text("m1")), ("token", Data::text("sk_live_x"))]))
        .of_type("monster.slain")
        .about("Monster", "m1");
    let asked = RunInput::new(&source, event, NOW).function("m").catalog(Catalog::from_json(CATALOG).unwrap()).recording(Recording::values());
    let (json, _) = traced_run(&asked, World::default(), Json::Null);
    let fired = json.iter().find(|e| e["kind"] == "call" && e["frame"] == "").unwrap();
    assert_eq!(fired["args"], json!({"monster": {"value": {"Name": "Dragon"}}}));
    let gate = json.iter().find(|e| e["kind"] == "gate").unwrap();
    assert_eq!(gate["reads"], json!({"monster": {"value": {"Name": "Dragon"}}}));
}

/// At `places`, a fired function and a block's names add nothing: they are
/// recorded at `values` only, so a `places` host reads the trace it read
/// before they were recorded.
#[test]
fn places_records_no_fired_call_and_no_block_names() {
    let source = movement("", "  monster-[n:Lair]-> {\n    t = n.Title\n  }\n");
    let file = crate::recording::file_hash(&source);
    let world = World { lair: vec!["note-1".into(), "note-2".into()], ..World::default() };
    let (json, _) = traced_run(&input(&source).recording(Recording::places()), world, Json::Null);
    let at = |line, col| json!({"file": file, "line": line, "col": col});
    assert_eq!(
        json,
        vec![
            json!({"kind": "recording", "traceVersion": 2, "level": "places", "files": [{"file": file, "path": null}]}),
            json!({"kind": "statement", "address": "s0", "place": at(4, 3)}),
            json!({"kind": "block", "root": "monster-[n:Lair]->", "positions": 2, "recorded": 2, "address": "s0", "place": at(4, 3)}),
            json!({"kind": "statement", "address": "s0.i0.s0", "place": at(5, 5)}),
            json!({"kind": "assign", "name": "t", "address": "s0.i0.s0", "place": at(5, 5)}),
            json!({"kind": "statement", "address": "s0.i1.s0", "place": at(5, 5)}),
            json!({"kind": "assign", "name": "t", "address": "s0.i1.s0", "place": at(5, 5)}),
        ]
    );
}

/// `items`, then `op` over them with a function of `params` answering `body`.
fn over_members(items: &str, op: &str, params: &str, answer: &str, after: &str) -> String {
    movement("", &format!("  items = [{items}]\n  out = {op}(items, ({params}) => {{\n    return {answer}\n  }}{after})\n"))
}

/// The `assign` entries of `name`, as (address, value).
fn bound(json: &[Json], name: &str) -> Vec<(String, Json)> {
    json.iter().filter(|e| e["kind"] == "assign" && e["name"] == name).map(|e| (e["address"].as_str().unwrap().to_string(), e["value"].clone())).collect()
}

/// A collection built-in's function binds its parameters on the trace at
/// each member it records, as a walk binds its names: an `assign` at the
/// member's address, at the statement's place, before the member's
/// statements, with its value: at `values` only.
#[test]
fn a_collection_function_s_parameters_are_bound_on_the_trace_at_each_member() {
    let source = over_members("1, 2, 3", "map", "x", "x", "");
    let file = crate::recording::file_hash(&source);
    let (json, _) = traced_with(&source, Recording::values());
    let at = |address: &str, value: Json| (address.to_string(), json!({"value": value}));
    assert_eq!(bound(&json, "x"), vec![at("s1.c0.i0", json!(1)), at("s1.c0.i1", json!(2)), at("s1.c0.i2", json!(3))]);
    let first = json.iter().position(|e| e["name"] == "x").unwrap();
    assert_eq!(json[first], json!({"kind": "assign", "name": "x", "value": {"value": 1}, "address": "s1.c0.i0", "place": {"file": file, "line": 5, "col": 3}}));
    assert_eq!(json[first + 1]["kind"], "statement");
    assert_eq!(json[first + 1]["address"], "s1.c0.i0.s0");
    // Every built-in that calls a function per member shares the binding.
    let (json, _) = traced_with(&over_members("1, 2, 3", "filter", "x", "x > 1", ""), Recording::values());
    assert_eq!(bound(&json, "x").len(), 3);
    let (json, _) = traced_with(&over_members("1, 2, 3", "reduce", "acc, x", "acc + x", ", 0"), Recording::values());
    assert_eq!(bound(&json, "acc"), vec![at("s1.c0.i0", json!(0)), at("s1.c0.i1", json!(1)), at("s1.c0.i2", json!(3))]);
    assert_eq!(bound(&json, "x").len(), 3);
    for below in [Some(Recording::places()), Some(Recording::none()), None] {
        let (json, _) = traced_with(&source, below);
        assert!(json.iter().all(|e| e["name"] != "x"), "{json:#?}");
    }
}

#[test]
fn a_map_of_twenty_five_members_records_twenty_parameters() {
    let items: Vec<String> = (0..25).map(|n| n.to_string()).collect();
    let (json, _) = traced_with(&over_members(&items.join(", "), "map", "x", "x", ""), Recording::values());
    let addresses: Vec<String> = bound(&json, "x").into_iter().map(|(address, _)| address).collect();
    assert_eq!(addresses, (0..20).map(|i| format!("s1.c0.i{i}")).collect::<Vec<_>>());
}

/// A parameter past the run's value budget keeps its place, and counts one
/// step left out.
#[test]
fn a_parameter_past_the_value_budget_keeps_its_place_and_counts_one_step_left_out() {
    let source = over_members(r#""abc", "abc", "abc""#, "map", "x", "x", "");
    // The fired function's argument, `items`, and one member's parameter.
    let budget = ENTERED_WITH + r#"["abc","abc","abc"]"#.len() + r#""abc""#.len();
    let (json, _) = traced_with(&source, Recording { max_value_bytes: budget, ..Recording::values() });
    let at = |address: &str, value: Json| (address.to_string(), value);
    assert_eq!(bound(&json, "x"), vec![at("s1.c0.i0", json!({"value": "abc"})), at("s1.c0.i1", Json::Null), at("s1.c0.i2", Json::Null)]);
    // Two parameters, and `out`.
    assert_eq!(json.last(), Some(&json!({"kind": "values_left_out", "steps": 3})));
}

const ITEM: &str = "node Item {\n  name: <text>\n}\n";

/// A write into a graph the run built names it: the binding its path starts
/// from and the edges it walks (none for a landing written in place). It is
/// a name, not data, so it is traced from `places` on, past the value
/// budget too. A write to a connected system names none.
#[test]
fn a_write_into_a_graph_the_run_built_names_it() {
    let source = movement_with(
        ITEM,
        "  bag = node { entries: <Item> order by arrival }\n  h = write bag-[:entries]-> { name: \"a\" }\n  write h { name: \"b\" }\n  write game-[:notes]-> { Title: \"x\" }\n",
    );
    let into = |recording: Recording| -> Vec<Json> { traced_with(&source, recording).0.into_iter().filter(|e| e["kind"] == "write").map(|e| e["into"].clone()).collect() };
    let named = vec![json!({"name": "bag", "path": ["entries"]}), json!({"name": "h", "path": []}), Json::Null];
    assert_eq!(into(Recording::places()), named);
    assert_eq!(into(Recording::values()), named);
    assert_eq!(into(Recording { max_value_bytes: 0, ..Recording::values() }), named);
    let (json, _) = traced_with(&source, Recording::values());
    let landed = json.iter().find(|e| e["kind"] == "write").unwrap();
    assert_eq!((&landed["outcome"], &landed["values"]), (&json!("not_landed"), &json!({"value": {"name": "a"}})));
    // Below `places` no write is traced at all.
    for below in [Some(Recording::none()), None] {
        assert!(traced_with(&source, below).0.iter().all(|e| e["kind"] != "write"));
    }
}

/// The graph a function fills names the binding it captured, at each
/// member's address.
#[test]
fn a_write_from_a_collection_function_names_the_graph_it_fills() {
    let source = movement_with(
        ITEM,
        "  bag = node { entries: <Item> order by arrival }\n  land = (s: <text>) => {\n    h = write bag-[:entries]-> { name: s }\n  }\n  map([\"a\", \"b\"], land)\n",
    );
    let (json, _) = traced_with(&source, Recording::values());
    let writes: Vec<(&Json, &Json, &Json)> = json.iter().filter(|e| e["kind"] == "write").map(|e| (&e["address"], &e["into"], &e["values"])).collect();
    let into = json!({"name": "bag", "path": ["entries"]});
    assert_eq!(
        writes,
        vec![(&json!("s2.c0.i0.s0"), &into, &json!({"value": {"name": "a"}})), (&json!("s2.c0.i1.s0"), &into, &json!({"value": {"name": "b"}}))]
    );
    assert_eq!(bound(&json, "s"), vec![("s2.c0.i0".to_string(), json!({"value": "a"})), ("s2.c0.i1".to_string(), json!({"value": "b"}))]);
}

/// A typed sort and `groupby` bind their function's parameter at each member too.
#[test]
fn sort_and_groupby_bind_their_function_s_parameter_at_each_member() {
    let at = |address: &str, value: Json| (address.to_string(), json!({"value": value}));
    let members = vec![at("s1.c0.i0", json!(3)), at("s1.c0.i1", json!(1)), at("s1.c0.i2", json!(2))];
    for (op, answer) in [("Number.sort", "x"), ("List.groupBy", "x > 1 ? \"big\" : \"small\"")] {
        let source = over_members("3, 1, 2", op, "x", answer, "");
        assert_eq!(bound(&traced_with(&source, Recording::values()).0, "x"), members, "{op}");
        assert!(traced_with(&source, Recording::places()).0.iter().all(|e| e["name"] != "x"), "{op}");
    }
}

/// A write that failed names no graph, though its path starts from one the
/// run built: it went into none.
#[test]
fn a_failed_write_names_no_graph() {
    let boom = format!("{ITEM}function boom(s: <text>) {{\n  if (s == \"a\") {{\n    fail(\"no ${{s}}\")\n  }}\n  return s\n}}\n");
    let source = movement_with(&boom, "  bag = node { entries: <Item> order by arrival }\n  write bag-[:entries]-> { name: boom(\"a\") }\n");
    let writes: Vec<Json> = traced_failing(&source, Recording::places()).into_iter().filter(|e| e["kind"] == "write").collect();
    assert_eq!(writes.len(), 1, "{writes:#?}");
    assert_eq!((&writes[0]["outcome"], writes[0].get("into")), (&json!("failed"), None));
}

/// A path that starts from an expression names no graph, though the record
/// it reads holds one the run built and the write went into it.
#[test]
fn a_write_whose_path_starts_from_an_expression_names_no_graph() {
    let source = movement_with(
        ITEM,
        "  bag = node { entries: <Item> order by arrival }\n  held = { k: bag }\n  write held.k-[:entries]-> { name: \"a\" }\n  write bag-[:entries]-> { name: \"b\" }\n",
    );
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut traced) = (World::default(), Traced::default());
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).trace(&mut traced), &input(&source).recording(Recording::places()))));
    // Both went into the run's own graph.
    assert!(ran.writes.iter().all(|w| matches!(w.get("local"), Some(Data::Map(_)))), "{:?}", ran.writes);
    assert_eq!(ran.writes.len(), 2);
    let writes: Vec<(Json, Option<Json>)> = traced.0.iter().map(|e| as_written(e.to_json())).filter(|e| e["kind"] == "write").map(|e| (e["outcome"].clone(), e.get("into").cloned())).collect();
    let into = json!({"name": "bag", "path": ["entries"]});
    assert_eq!(writes, vec![(json!("not_landed"), None), (json!("not_landed"), Some(into))]);
}

/// A write through a built node's edge that lands on a record a connected
/// system holds reached that system: it names no graph.
#[test]
fn a_write_through_a_built_node_s_edge_onto_a_system_s_record_names_no_graph() {
    let source = movement_with("", "  bag = node { lair: monster-[:Lair]-> }\n  write bag-[:lair]-> { unique by (Title), Title: \"Cave\" }\n");
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut traced) = (World::default(), Traced::default());
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).trace(&mut traced), &input(&source).recording(Recording::places()))));
    let stored: Vec<(Option<&str>, Option<&str>)> = ran.writes.iter().map(|w| (w.get("adapterType").and_then(Data::as_text), w.get("externalId").and_then(Data::as_text))).collect();
    assert_eq!(stored, vec![(Some("world"), Some("note-lair"))]);
    let writes: Vec<Json> = traced.0.iter().map(|e| as_written(e.to_json())).filter(|e| e["kind"] == "write").collect();
    assert_eq!(writes.len(), 1, "{writes:#?}");
    assert_eq!((&writes[0]["outcome"], writes[0].get("into")), (&json!("landed"), None));
}

/// A collection built-in says how many members it ran and how many of them
/// the trace follows, as a walk's block says of its landings: a `block`
/// named for the built-in, at the op's own address (its members' parent),
/// before its first member, from `places` on. It asks for no hand-over of
/// its own.
#[test]
fn a_collection_built_in_counts_its_members_as_a_walk_counts_its_landings() {
    let items: Vec<String> = (0..25).map(|n| n.to_string()).collect();
    let source = over_members(&items.join(", "), "map", "x", "x", "");
    let file = crate::recording::file_hash(&source);
    let counted = json!({"kind": "block", "root": "map", "positions": 25, "recorded": 20, "address": "s1.c0", "place": {"file": file, "line": 5, "col": 3}});
    for (recording, first) in [(Recording::places(), "s1.c0.i0.s0"), (Recording::values(), "s1.c0.i0")] {
        let (json, appends) = traced_with(&source, recording);
        let at = json.iter().position(|e| e["kind"] == "block").unwrap();
        assert_eq!(json[at], counted);
        assert_eq!(json.iter().filter(|e| e["kind"] == "block").count(), 1);
        assert!(json[..at].iter().all(|e| !e["address"].as_str().is_some_and(|address| address.starts_with("s1.c0."))), "{json:#?}");
        assert_eq!(json[at + 1]["address"], first);
        assert_eq!(appends, 1);
    }
    for below in [Some(Recording::none()), None] {
        assert!(traced_with(&source, below).0.iter().all(|e| e["kind"] != "block"));
    }
    for (op, params, answer, after) in [
        ("filter", "x", "x > 1", ""),
        ("reduce", "acc, x", "acc + x", ", 0"),
        ("List.groupBy", "x", "x > 1 ? \"big\" : \"small\"", ""),
        ("List.keyBy", "x", "\"k${x}\"", ""),
        ("Number.sort", "x", "x", ""),
    ] {
        let (json, _) = traced_with(&over_members("3, 1, 2", op, params, answer, after), Recording::places());
        let blocks: Vec<(&Json, &Json, &Json)> = json.iter().filter(|e| e["kind"] == "block").map(|e| (&e["root"], &e["positions"], &e["recorded"])).collect();
        assert_eq!(blocks, vec![(&json!(op), &json!(3), &json!(3))], "{op}");
    }
}

// ── fire ──

/// `Decide`, which a fire starts, beside the movement.
const DECIDE: &str = "function Decide(name: <text>) {\n  x = 1\n}\n";

/// A run of `asked` through the JSON boundary on a host that serves
/// `runs.fire` (or not, `serves_runs`) and answers it with `fired`'s answer
/// to each request's args; a walk of the monster's lair lands on two notes.
struct FireRun {
    outcome: Outcome,
    /// Each `runs.fire` request's args, in order.
    fires: Vec<Json>,
    /// Every request, by label, in order.
    labels: Vec<String>,
    /// The trace entries handed over, in order.
    trace: Vec<Json>,
}

fn fire_run(asked: &RunInput, serves_runs: bool, mut fired: impl FnMut(&Json) -> Json) -> FireRun {
    let mut wire = Wire::new(WireWorld::default(), |label, args| match label {
        "runs.fire" => Some(fired(args)),
        "adapters.call" if args["method"] == "getRelated" => {
            let note = |id: &str, title: &str| {
                o(vec![(
                    "position",
                    o(vec![("recordType", json!("Note")), ("identity", o(vec![("kind", json!("stable")), ("recordId", json!(id)), ("data", o(vec![("Title", json!(title))]))]))]),
                )])
            };
            Some(json!({ "result": l(vec![note("note-1", "Cave"), note("note-2", "Pit")]) }))
        }
        _ => None,
    });
    let mut serves = Hosts::new().serves();
    if serves_runs {
        serves.push("runs.fire");
    }
    let outcome = wire.drive_serving(asked, Entry::Run, &serves);
    let trace = wire
        .args_of("trace.append")
        .into_iter()
        .flat_map(|args| match crate::env::json_of_js(&crate::env::decode(&args["entries"]).unwrap()) {
            Json::Array(entries) => entries.into_iter().map(as_written).collect::<Vec<_>>(),
            other => panic!("entries: {other}"),
        })
        .collect();
    let fires = wire.args_of("runs.fire").into_iter().cloned().collect();
    let labels = wire.seen.iter().map(|(label, _)| label.clone()).collect();
    FireRun { outcome, fires, labels, trace }
}

/// The catalog with the project's files, by path.
fn catalog_with_files(files: &[(&str, &str)]) -> Catalog {
    let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
    catalog["files"] = files.iter().map(|(path, source)| (path.to_string(), json!({ "source": source }))).collect::<serde_json::Map<_, _>>().into();
    Catalog::from_json(&catalog.to_string()).unwrap()
}

fn started(_: &Json) -> Json {
    json!({ "run": "r2" })
}

fn failed(outcome: &Outcome) -> (Option<String>, String) {
    match outcome {
        Outcome::Failed(failure) => (failure.code.clone(), failure.message.clone()),
        other => panic!("not failed: {other:?}"),
    }
}

#[test]
fn a_fire_asks_the_host_once_and_carries_on() {
    let source = movement(DECIDE, "  fire Decide(monster.Name)\n  after = monster.Slayer\n");
    assert_eq!(errors(&source), vec![]);
    let ran = fire_run(&input(&source), true, started);
    assert!(matches!(ran.outcome, Outcome::Finished(_)), "{:?}", ran.outcome);
    assert_eq!(ran.fires.len(), 1, "{:?}", ran.labels);
    let fire = &ran.fires[0];
    assert_eq!((&fire["function"], &fire["key"], &fire["file"], &fire["segmentId"]), (&json!("Decide"), &json!("s0"), &Json::Null, &json!("segment")));
    assert_eq!(fire["imported"], json!(false), "{fire}");
    assert_eq!(fire["args"].as_array().map(Vec::len), Some(1), "{fire}");
    // The statement after the fire ran, after it.
    let fired_at = ran.labels.iter().position(|label| label == "runs.fire").unwrap();
    assert!(ran.labels[fired_at + 1..].iter().any(|label| label == "adapters.call"), "{:?}", ran.labels);
}

#[test]
fn a_fire_in_a_walk_keys_each_round_apart() {
    let source = movement(DECIDE, "  monster-[n:Lair]-> {\n    fire Decide(n.Title)\n  }\n");
    assert_eq!(errors(&source), vec![]);
    let ran = fire_run(&input(&source), true, started);
    assert!(matches!(ran.outcome, Outcome::Finished(_)), "{:?}", ran.outcome);
    let keys: Vec<&Json> = ran.fires.iter().map(|fire| &fire["key"]).collect();
    assert_eq!(keys, vec![&json!("s0.i0.s0"), &json!("s0.i1.s0")]);
}

#[test]
fn a_fire_at_the_cap_fails_the_run() {
    let source = movement(DECIDE, "  fire Decide(monster.Name)\n  after = monster.Slayer\n");
    let ran = fire_run(&input(&source), true, |_| json!({ "refused": "cap", "message": "this run has started its 100 runs" }));
    let (code, message) = failed(&ran.outcome);
    assert_eq!(code.as_deref(), Some("MOVENG_FIRE_CAP"));
    assert!(message.contains("this run has started its 100 runs"), "{message}");
    // The run stopped at the fire.
    let fired_at = ran.labels.iter().position(|label| label == "runs.fire").unwrap();
    assert!(!ran.labels[fired_at + 1..].iter().any(|label| label == "adapters.call"), "{:?}", ran.labels);
}

#[test]
fn a_fire_the_host_cannot_place_fails_the_run() {
    let source = movement(DECIDE, "  fire Decide(monster.Name)\n");
    for (refused, code) in [("missing", "MOVENG_FIRE_MISSING"), ("misfit", "MOVENG_FIRE_MISFIT")] {
        let ran = fire_run(&input(&source), true, |_| json!({ "refused": refused, "message": "there is no function Decide in its file" }));
        let (got, message) = failed(&ran.outcome);
        assert_eq!(got.as_deref(), Some(code), "{refused}");
        assert!(message.contains("there is no function Decide in its file"), "{message}");
    }
    // An answer that is neither is the host's mistake, named.
    let ran = fire_run(&input(&source), true, |_| json!({ "refused": "later", "message": "m" }));
    let (code, message) = failed(&ran.outcome);
    assert_eq!(code.as_deref(), Some("MOVENG_RUNTIME"));
    assert!(message.contains("runs.fire answered something malformed"), "{message}");
}

#[test]
fn a_dry_run_fires_nothing() {
    let source = movement(DECIDE, "  fire Decide(monster.Name)\n");
    let mut asked = input(&source).recording(Recording::values());
    asked.dry_run = true;
    let ran = fire_run(&asked, true, started);
    assert!(matches!(ran.outcome, Outcome::Finished(_)), "{:?}", ran.outcome);
    assert!(ran.fires.is_empty(), "{:?}", ran.labels);
    let fired: Vec<&Json> = ran.trace.iter().filter(|entry| entry["kind"] == "fired").collect();
    assert_eq!(fired.len(), 1, "{:#?}", ran.trace);
    assert_eq!(fired[0]["function"], json!("Decide"));
    assert!(fired[0].get("run").is_none(), "{}", fired[0]);
}

/// A rehearsal asks no host to start a run, so a host that starts none
/// rehearses a fire as one that does.
#[test]
fn a_dry_run_fires_nothing_on_a_host_without_the_family() {
    let source = movement(DECIDE, "  fire Decide(monster.Name)\n");
    let mut asked = input(&source).recording(Recording::values());
    asked.dry_run = true;
    let ran = fire_run(&asked, false, started);
    assert!(matches!(ran.outcome, Outcome::Finished(_)), "{:?}", ran.outcome);
    assert!(ran.fires.is_empty(), "{:?}", ran.labels);
    let fired: Vec<&Json> = ran.trace.iter().filter(|entry| entry["kind"] == "fired").collect();
    assert_eq!(fired.len(), 1, "{:#?}", ran.trace);
    assert_eq!(fired[0]["function"], json!("Decide"));
}

#[test]
fn a_fire_is_traced_with_the_run_it_started() {
    let source = movement(DECIDE, "  fire Decide(monster.Name)\n");
    let file = crate::recording::file_hash(&source);
    let ran = fire_run(&input(&source).recording(Recording::values()), true, started);
    let fired: Vec<&Json> = ran.trace.iter().filter(|entry| entry["kind"] == "fired").collect();
    assert_eq!(
        fired,
        vec![&json!({ "kind": "fired", "function": "Decide", "run": "r2", "arguments": [{ "value": "Dragon" }], "address": "s0", "place": { "file": file, "line": 7, "col": 3 } })]
    );
    assert_eq!(ran.trace[0]["traceVersion"], json!(2));
    // From `places` on, with no values; with no recording, not at all.
    let ran = fire_run(&input(&source).recording(Recording::places()), true, started);
    let fired: Vec<&Json> = ran.trace.iter().filter(|entry| entry["kind"] == "fired").collect();
    assert_eq!(fired, vec![&json!({ "kind": "fired", "function": "Decide", "run": "r2", "address": "s0", "place": { "file": file, "line": 7, "col": 3 } })]);
    let ran = fire_run(&input(&source), true, started);
    assert!(ran.trace.iter().all(|entry| entry["kind"] != "fired"), "{:#?}", ran.trace);
}

#[test]
fn a_host_without_the_family_fails_the_fire() {
    let source = movement(DECIDE, "  fire Decide(monster.Name)\n  after = monster.Slayer\n");
    let ran = fire_run(&input(&source), false, started);
    let (code, _) = failed(&ran.outcome);
    assert_eq!(code.as_deref(), Some("MOVENG_FIRE_UNSERVED"));
    assert!(ran.fires.is_empty(), "{:?}", ran.labels);
}

/// `decide`, exported from a library, and `intake`, which fires its
/// neighbour there.
const LIBRARY: &str = "export function decide(name: <text>) {\n  x = 1\n}\nexport function intake(name: <text>) {\n  fire decide(name)\n}\n";

#[test]
fn a_fire_of_an_import_names_its_file_and_own_name() {
    let source = movement("import { decide as d } from \"lib/decide\"\n", "  fire d(monster.Name)\n");
    let asked = input(&source).catalog(catalog_with_files(&[("lib/decide", LIBRARY)]));
    let ran = fire_run(&asked, true, started);
    assert!(matches!(ran.outcome, Outcome::Finished(_)), "{:?}", ran.outcome);
    assert_eq!((&ran.fires[0]["file"], &ran.fires[0]["function"]), (&json!("lib/decide"), &json!("decide")));
    // Reached through an import: the host holds it to what the file exports.
    assert_eq!(ran.fires[0]["imported"], json!(true));
}

#[test]
fn a_fire_inside_a_library_names_that_library() {
    let source = movement("import { intake } from \"lib/decide\"\n", "  intake(monster.Name)\n");
    let asked = input(&source).catalog(catalog_with_files(&[("lib/decide", LIBRARY)]));
    let ran = fire_run(&asked, true, started);
    assert!(matches!(ran.outcome, Outcome::Finished(_)), "{:?}", ran.outcome);
    assert_eq!((&ran.fires[0]["file"], &ran.fires[0]["function"], &ran.fires[0]["key"]), (&json!("lib/decide"), &json!("decide"), &json!("s0.c0.s0")));
    // Its neighbour, reached from inside its own file, whether exported or not.
    assert_eq!(ran.fires[0]["imported"], json!(false));
}

/// `decide` reads a field of the record it is handed and writes with the
/// file's connection: what a run a fire started does with what it was sent.
const RECORDS: &str = "function decide(monster: <game-[:Monster]->>, note: <text>) {\n  name = monster.Name\n  write game-[:notes]-> { Title: \"${name} ${note}\" }\n}\n";

/// The movement, with `decide` after the connection it writes with.
fn with_records(body: &str) -> String {
    format!("import {{ world }} from adapters\ngame = connect world\n{RECORDS}function m(monster: <game-[:Monster]->>) {{\n{body}}}\nlisten to game-[:Monster]-> fire m\n")
}

/// A run of `decide` started from `args`, as the runner starts one a fire
/// asked for: the titles it wrote.
fn decided(source: &str, args: Vec<Json>) -> Vec<String> {
    let mut asked = RunInput::new(source, Event::new("world", Data::Null), NOW).function("decide").catalog(Catalog::from_json(CATALOG).unwrap());
    asked.args = Some(args);
    let mut wire = Wire::new(WireWorld::default(), |_, _| None);
    let outcome = wire.drive_serving(&asked, Entry::Run, &Hosts::new().serves());
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    wire.args_of("adapters.call")
        .into_iter()
        .filter(|args| args["method"] == "createRecord")
        .map(|args| {
            let call = Data::from_wire(&args["args"]).unwrap();
            call.get("fields").and_then(|f| f.get("Title")).and_then(Data::as_text).unwrap_or_default().to_string()
        })
        .collect()
}

/// A run started from arguments, one a record read from a connection,
/// reads the record's fields through its system and writes with the file's
/// connection, as a run an event started does.
#[test]
fn a_run_started_from_a_record_argument_reads_it_and_writes() {
    let source = with_records("  x = 1\n");
    assert_eq!(errors(&source), vec![]);
    let record = o(vec![
        ("kind", json!("sourcePosition")),
        ("position", o(vec![("recordType", json!("Monster")), ("identity", o(vec![("kind", json!("stable")), ("recordId", json!("m7")), ("data", o(vec![("Name", json!("Wyrm"))]))]))])),
        ("read", o(vec![("instanceName", json!("game")), ("instance", o(vec![("name", json!("game")), ("adapterSlug", json!("world"))]))])),
    ]);
    let text = o(vec![("kind", json!("value")), ("value", json!("slain"))]);
    assert_eq!(decided(&source, vec![record, text]), vec!["Wyrm slain"]);
}

/// The pieces meet: a function fires another with its own trigger record
/// and a text; what the host was sent fits the function as its file reads,
/// and a run started from exactly that reads the record and the text.
#[test]
fn a_fired_run_stands_on_the_arguments_it_was_sent() {
    let source = with_records("  fire decide(monster, \"slain\")\n");
    assert_eq!(errors(&source), vec![]);
    let ran = fire_run(&input(&source), true, started);
    assert!(matches!(ran.outcome, Outcome::Finished(_)), "{:?}", ran.outcome);
    let args: Vec<Json> = ran.fires[0]["args"].as_array().unwrap().clone();
    let target = crate::fire::FireTarget { source: &source, function: "decide", exported: false };
    assert_eq!(crate::fire::fire_fits(&target, &Catalog::from_json(CATALOG).unwrap().snapshot, &args), Ok(()));
    assert_eq!(decided(&source, args), vec!["Dragon slain"]);
}

/// A run started from arguments has no event: an argument that says it is
/// the event misfits as the run is entered, before the body runs.
#[test]
fn an_argument_that_is_the_event_misfits_a_run_with_no_event() {
    let source = with_records("  fire decide(monster, \"slain\")\n");
    assert_eq!(errors(&source), vec![]);
    let mut asked = RunInput::new(&source, Event::new("world", Data::Null), NOW).function("m").catalog(Catalog::from_json(CATALOG).unwrap());
    asked.args = Some(vec![o(vec![("kind", json!("event"))])]);
    let mut wire = Wire::new(WireWorld::default(), |label, _| (label == "runs.fire").then(|| json!({ "run": "r2" })));
    let mut serves = Hosts::new().serves();
    serves.push("runs.fire");
    let outcome = wire.drive_serving(&asked, Entry::Run, &serves);
    let (code, message) = failed(&outcome);
    assert_eq!(code.as_deref(), Some("MOVENG_FIRE_MISFIT"), "{message}");
    assert!(message.contains("'monster' of 'm' is the event, and a run started from arguments has none"), "{message}");
    assert!(wire.args_of("runs.fire").is_empty());
}

/// The event held inside an argument (a record value) fails the run as it
/// is read, rather than the engine when the body reads it.
#[test]
fn the_event_held_inside_an_argument_fails_a_run_with_no_event() {
    let source = with_records("  name = monster.Name\n");
    assert_eq!(errors(&source), vec![]);
    let mut asked = RunInput::new(&source, Event::new("world", Data::Null), NOW).function("m").catalog(Catalog::from_json(CATALOG).unwrap());
    let held = o(vec![("kind", json!("record")), ("binding", o(vec![("kind", json!("event"))]))]);
    asked.args = Some(vec![o(vec![("kind", json!("recordValue")), ("value", held)])]);
    let outcome = Wire::new(WireWorld::default(), |_, _| None).drive_serving(&asked, Entry::Run, &Hosts::new().serves());
    let (code, message) = failed(&outcome);
    assert_eq!(code.as_deref(), Some("MOVENG_RUNTIME"), "{message}");
    assert!(message.contains("holds the event, and this run has none"), "{message}");
}

/// The monster, as a fire sends it: a record of `game`, which names its system.
fn the_monster() -> Json {
    o(vec![
        ("kind", json!("sourcePosition")),
        ("position", o(vec![("recordType", json!("Monster")), ("identity", o(vec![("kind", json!("stable")), ("recordId", json!("m1")), ("data", o(vec![("Name", json!("Dragon")), ("Slayer", json!("Ada"))]))]))])),
        ("read", o(vec![("instanceName", json!("game")), ("instance", o(vec![("name", json!("game")), ("adapterSlug", json!("world"))]))])),
    ])
}

/// A hop's WHERE walks a rootless EXISTS off each landing through the graph
/// the landing came from: a run started from arguments has no event's graph
/// to walk it through, and keeps the notes an event's run keeps.
#[test]
fn a_fired_run_walks_with_a_rootless_exists() {
    let source = movement("", "  monster-[n:Lair WHERE exists(-[:Comments]->)]-> {\n    write game-[:notes]-> { Title: n.Title }\n  }\n");
    assert_eq!(errors(&source), vec![]);
    let world = || World { lair: vec!["note-1".into(), "note-2".into()], commented: vec!["note-2".into()], ..World::default() };
    let mut by_event = world();
    finished(block_on(run(&mut Hosts::new().adapters(&mut by_event), &input(&source))));
    let mut fired = input(&source);
    fired.args = Some(vec![the_monster()]);
    let mut by_args = world();
    finished(block_on(run(&mut Hosts::new().adapters(&mut by_args), &fired)));
    assert_eq!(titles(&by_event), vec!["Cave"], "the event's run keeps the one note commented on");
    assert_eq!(titles(&by_args), titles(&by_event));
}

/// `watch`, which a fire starts with a note: it waits on the note's comments.
const WATCHED: &str = "function watch(n: <game-[:Note]->>) {\n  c = await new n-[:Comments]->\n  write game-[:notes]-> { Title: \"comment ${c.Body}\" }\n}\n";

/// A run of `watch` started from `args`, as the runner starts one a fire
/// asked for, with the note `note-7`.
fn watching(source: &str) -> RunInput {
    let note = o(vec![
        ("kind", json!("sourcePosition")),
        ("position", o(vec![("recordType", json!("Note")), ("identity", o(vec![("kind", json!("stable")), ("recordId", json!("note-7")), ("data", o(vec![("Title", json!("Cave"))]))]))])),
        ("read", o(vec![("instanceName", json!("game")), ("instance", o(vec![("name", json!("game")), ("adapterSlug", json!("world"))]))])),
    ]);
    let mut asked = input(source).function("watch");
    asked.args = Some(vec![note]);
    asked
}

/// A fired function's record argument enters the run as a call's does: the
/// waits the function awaits off it open as the run starts, so it parks on
/// the edge and resumes when a comment arrives.
#[test]
fn a_fired_function_awaits_an_edge_of_its_record_argument() {
    let source = movement_with(WATCHED, "  x = 1\n");
    assert_eq!(errors(&source), vec![]);
    let asked = watching(&source);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &asked)).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let (_, key) = parks.wait_on("Comments");
    assert_eq!(key, "ticket:note-7");
    let park = parks.wait_parks.remove(0);
    parks.arrives("Comments", &key, "comment-1", "hi");
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &asked, &park.state, Wake::Arrival)).unwrap();
    assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    assert_eq!(titles(&world), vec!["comment hi"]);
}

/// A fired run's argument waits count from the fire (`triggerMark`), not
/// from its start: a comment that arrived between the two answers `await
/// new` without a park.
#[test]
fn a_fired_function_sees_an_arrival_from_before_it_started() {
    let source = movement_with(WATCHED, "  x = 1\n");
    let (mut world, mut parks) = (World::default(), Parks::default());
    let mut asked = watching(&source);
    asked.trigger_mark = Some(0);
    parks.arrives("Comments", "ticket:note-7", "comment-1", "early");
    let ran = finished(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &asked)));
    assert_eq!(ran.parked_address, None);
    assert_eq!(titles(&world), vec!["comment early"]);
    assert_eq!(parks.waits[0].since, 0);
}

/// The waits open on the run's first entry only: a resume, entered with the
/// same arguments, reads the wait the record parked with.
#[test]
fn a_resumed_fired_function_opens_its_argument_s_wait_once() {
    let source = movement_with(WATCHED, "  x = 1\n");
    let asked = watching(&source);
    let (mut world, mut parks) = (World::default(), Parks::default());
    block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &asked)).unwrap();
    assert_eq!(parks.opened, 1);
    let park = parks.wait_parks.remove(0);
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &asked, &park.state, Wake::Arrival)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
    assert_eq!(parks.opened, 1, "the resume opened no wait");
    assert!(world.notes.is_empty());
}


// ── what a park saves of each held value's declaration and type ──

/// `state` as plain JSON, off the eval wire.
fn plain(state: &ParkedState) -> Json {
    crate::env::json_of_js(&crate::env::decode(&state.0).unwrap())
}

/// Every name a state holds in any scope (a chain's, a frame's, a closure's
/// capture), with its descriptor, wherever it is.
fn held_names(state: &Json) -> Vec<(String, Json)> {
    fn walk(json: &Json, out: &mut Vec<(String, Json)>) {
        match json {
            Json::Object(object) => {
                for (key, value) in object {
                    if (key == "bindings" || key == "captured") && let Json::Object(names) = value {
                        for (name, descriptor) in names {
                            out.push((name.clone(), descriptor.clone()));
                        }
                    }
                    walk(value, out);
                }
            }
            Json::Array(items) => items.iter().for_each(|item| walk(item, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(state, &mut out);
    out
}

/// The `declared` member `name` is saved with, the one place it is held.
fn declared(state: &Json, name: &str) -> Json {
    let found: Vec<Json> = held_names(state).into_iter().filter(|(n, _)| n == name).map(|(_, d)| d["declared"].clone()).collect();
    assert!(!found.is_empty(), "{name} is not held: {state}");
    assert!(found.iter().all(|d| *d == found[0]), "{name} is held with different declarations: {found:?}");
    found[0].clone()
}

/// The names the last park on this thread held without a declaration (a
/// file's own scope, made again on resume, holds none).
fn undeclared() -> Vec<String> {
    crate::park::UNDECLARED.with(|undeclared| undeclared.borrow().clone())
}

/// Proves every held name was keyed: each carries a `declared`, the state
/// says so (`heldTypes`), and each declaration is one the checker's answer
/// lists for `source`, with the type it lists.
fn every_name_is_declared_as_the_checker_lists(state: &Json, source: &str, catalog: &str) {
    assert_eq!(undeclared(), Vec::<String>::new(), "names held without a declaration: {state}");
    assert_eq!(state["heldTypes"], json!(1), "{state}");
    let snapshot = movement_parser::catalog::types::CatalogSnapshot::load(catalog).unwrap();
    let program = movement_parser::stmt::parse_program(source, false).unwrap();
    let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::env_services::EnvZones };
    let answer = movement_checker::answer::check_answer_with(&program, &snapshot, options, movement_checker::answer::Asked { bindings: true, resume: None, functions: false }).to_json();
    let listed = answer["bindings"].as_array().unwrap();
    for (name, descriptor) in held_names(state).into_iter().filter(|(_, d)| d.get("declared").is_some()) {
        let declared = &descriptor["declared"];
        let entry = listed
            .iter()
            .find(|b| b["name"] == json!(name) && b["at"] == declared["at"] && b.get("file") == declared.get("file"))
            .unwrap_or_else(|| panic!("{name} declared at {declared} is not among the checker's bindings: {listed:?}"));
        assert_eq!(entry.get("type"), declared.get("type"), "{name}");
    }
}

/// The run parked on its first `sleep`: its state, as the timer holds it.
fn parked_on_sleep(source: &str, input: &RunInput) -> (ParkedState, World, Parks) {
    assert_eq!(errors(source), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), input)).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let state = parks.timers.pop().unwrap().state;
    (state, world, parks)
}

#[test]
fn a_parked_run_saves_each_plain_values_type() {
    let source = movement("", "  n = 1\n  t = \"x\"\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${t}${n}\" }\n");
    let (state, _, _) = parked_on_sleep(&source, &input(&source));
    let state = plain(&state);
    assert_eq!(declared(&state, "n"), json!({ "at": [4, 3], "type": { "field": "number" } }));
    assert_eq!(declared(&state, "t"), json!({ "at": [5, 3], "type": { "field": "text" } }));
    every_name_is_declared_as_the_checker_lists(&state, &source, CATALOG);
}

#[test]
fn a_parked_run_saves_live_for_a_held_record() {
    let source = movement("", "  t = write game-[:tickets]-> { Subject: monster.Name }\n  await sleep(1h)\n  write game-[:notes]-> { Title: t.Subject }\n");
    let (state, _, _) = parked_on_sleep(&source, &input(&source));
    let state = plain(&state);
    assert_eq!(declared(&state, "t"), json!({ "at": [4, 3], "type": { "live": true } }));
    assert_eq!(declared(&state, "monster"), json!({ "at": [3, 12], "type": { "live": true } }));
    every_name_is_declared_as_the_checker_lists(&state, &source, CATALOG);
}

#[test]
fn a_value_captured_by_a_held_closure_is_saved_with_its_type() {
    let adder = "function adder(k: <number>) {\n  g = (x: <number>) => { return x + k }\n  return g\n}\n";
    let source = movement_with(adder, "  f = adder(2)\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${f(1)}\" }\n");
    let (state, _, _) = parked_on_sleep(&source, &input(&source));
    let state = plain(&state);
    assert_eq!(declared(&state, "k"), json!({ "at": [3, 16], "type": { "field": "number" } }));
    every_name_is_declared_as_the_checker_lists(&state, &source, CATALOG);
}

/// What a resume hands its check: each declaration the state holds a value
/// of, the closure's capture among them, with the type it was saved with.
#[test]
fn the_held_declarations_are_read_back_from_a_parked_state() {
    let adder = "function adder(k: <number>) {\n  g = (x: <number>) => { return x + k }\n  return g\n}\n";
    let source = movement_with(adder, "  f = adder(2)\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${f(1)}\" }\n");
    let (state, _, _) = parked_on_sleep(&source, &input(&source));
    let held: Vec<(String, (u32, u32), Option<Json>)> = crate::park::held_declarations(&state.0).into_iter().map(|h| (h.name, h.at, h.written)).collect();
    let live = Some(json!({ "live": true }));
    assert_eq!(
        held,
        vec![
            ("monster".into(), (7, 12), live.clone()),
            ("f".into(), (8, 3), live.clone()),
            ("k".into(), (3, 16), Some(json!({ "field": "number" }))),
            ("g".into(), (4, 3), live),
        ]
    );
}

/// The catalog the run resumes under types a monster's name as a number.
fn renamed_catalog() -> String {
    CATALOG.replacen(r#""Name": "text", "Slayer""#, r#""Name": "number", "Slayer""#, 1)
}

#[test]
fn a_second_park_keeps_the_first_parks_type() {
    let source = movement("", "  name = monster.Name\n  await sleep(1h)\n  later = monster.Name\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${name}${later}\" }\n");
    let (first, mut world, mut parks) = parked_on_sleep(&source, &input(&source));
    assert_eq!(declared(&plain(&first), "name"), json!({ "at": [4, 3], "type": { "field": "text" } }));
    let renamed = input(&source).catalog(Catalog::from_json(&renamed_catalog()).unwrap());
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &renamed, &first, Wake::Timer)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
    let second = plain(&parks.timers.pop().unwrap().state);
    assert_eq!(declared(&second, "name"), json!({ "at": [4, 3], "type": { "field": "text" } }), "the type it was saved with");
    assert_eq!(declared(&second, "later"), json!({ "at": [6, 3], "type": { "field": "number" } }), "this stretch's type");
    assert_eq!(second["heldTypes"], json!(1));
}

/// What a resumed run binds as it finishes the statements it parked in (a
/// call's value in its caller, an await's answer) is declared by them.
#[test]
fn names_bound_while_a_resume_finishes_its_statements_are_declared() {
    let wait = "function wait(s: <text>) {\n  await sleep(1h)\n  return s\n}\n";
    let source = movement_with(wait, "  r = wait(\"a\")\n  e = await sleep(1h)\n  await sleep(1h)\n  write game-[:notes]-> { Title: r }\n");
    let (mut state, mut world, mut parks) = parked_on_sleep(&source, &input(&source));
    for _ in 0..2 {
        let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &state, Wake::Timer)).unwrap();
        assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
        state = parks.timers.pop().unwrap().state;
    }
    let state = plain(&state);
    assert_eq!(declared(&state, "r"), json!({ "at": [8, 3], "type": { "field": "text" } }));
    every_name_is_declared_as_the_checker_lists(&state, &source, CATALOG);
    assert_eq!(declared(&state, "e")["at"], json!([9, 3]));
}

#[test]
fn a_held_value_with_no_written_type_is_saved_without_one() {
    let source = movement("", "  d = { a: monster, b: 1 }\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${d.b}\" }\n");
    let (state, _, _) = parked_on_sleep(&source, &input(&source));
    let state = plain(&state);
    assert_eq!(declared(&state, "d"), json!({ "at": [4, 3] }));
    every_name_is_declared_as_the_checker_lists(&state, &source, CATALOG);
}

/// An arm of `all` that names a function runs over a flat copy of the
/// function's file scope. The functions in it are the file's own, made again
/// from the program on every resume, so they need no declaration: the state
/// still says every held name is typed, across a resume too.
#[test]
fn a_file_level_function_named_by_an_arm_still_needs_no_declaration() {
    let functions = "function slow() {\n  w = 1\n  await sleep(1h)\n  v = 2\n  await sleep(1h)\n  return \"slow ${w}${v}\"\n}\nfunction quick() {\n  return \"quick\"\n}\n";
    let source = movement_with(functions, "  r = all(slow, quick)\n  write game-[:notes]-> { Title: \"${r[0]}+${r[1]}\" }\n");
    let (first, mut world, mut parks) = parked_on_sleep(&source, &input(&source));
    let first = plain(&first);
    assert_eq!(declared(&first, "w"), json!({ "at": [4, 3], "type": { "field": "number" } }));
    every_name_is_declared_as_the_checker_lists(&first, &source, CATALOG);
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &ParkedState(wire(first)), Wake::Timer)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
    let second = plain(&parks.timers.pop().unwrap().state);
    assert_eq!(declared(&second, "v"), json!({ "at": [6, 3], "type": { "field": "number" } }));
    every_name_is_declared_as_the_checker_lists(&second, &source, CATALOG);
}

/// A file's own plain value is saved from the run, not made again from the
/// program: an arm that reads it runs over a flat copy of the file's names,
/// and a resume rebuilds that copy's value from the saved data. So it is
/// saved with the place and type of the file level assignment, and kept so
/// across a resume.
#[test]
fn a_file_level_value_read_by_an_arm_is_saved_with_its_type() {
    let functions = "limit = 3\nfunction slow() {\n  await sleep(1h)\n  await sleep(1h)\n  return \"slow ${limit}\"\n}\nfunction quick() {\n  return \"quick\"\n}\n";
    let source = movement_with(functions, "  r = all(slow, quick)\n  write game-[:notes]-> { Title: \"${r[0]}+${r[1]}\" }\n");
    let saved_with = |state: &Json| -> Vec<Json> { held_names(state).into_iter().filter(|(n, _)| n == "limit").filter_map(|(_, d)| d.get("declared").cloned()).collect() };
    let expected = json!({ "at": [3, 1], "type": { "field": "number" } });
    let (first, mut world, mut parks) = parked_on_sleep(&source, &input(&source));
    let first = plain(&first);
    assert_eq!(saved_with(&first), vec![expected.clone()], "{first}");
    every_name_is_declared_as_the_checker_lists(&first, &source, CATALOG);
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &ParkedState(wire(first)), Wake::Timer)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
    let second = plain(&parks.timers.pop().unwrap().state);
    assert_eq!(saved_with(&second), vec![expected], "{second}");
    every_name_is_declared_as_the_checker_lists(&second, &source, CATALOG);
}

/// A name the run holds that the engine does not know the declaration of
/// withholds the marker: a resume then checks the run as it always did.
/// (The engine keys every name a program can bind; this one's saved
/// declaration is spoiled by hand, the marker kept.)
#[test]
fn a_binding_with_no_declaration_withholds_the_marker() {
    let source = movement("", "  n = 1\n  await sleep(1h)\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${n}\" }\n");
    let (first, mut world, mut parks) = parked_on_sleep(&source, &input(&source));
    let mut first = plain(&first);
    first["scopeChain"][1]["bindings"]["n"]["declared"] = json!("does not read");
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &ParkedState(wire(first)), Wake::Timer)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
    let second = plain(&parks.timers.pop().unwrap().state);
    assert_eq!(second.get("heldTypes"), None, "{second}");
    assert_eq!(undeclared(), vec!["n".to_string()]);
}

/// A state written before declarations were saved resumes, and the park it
/// parks at next saves none for what it rebuilt from it: no marker.
#[test]
fn a_state_from_before_reads_as_before() {
    fn strip(json: &mut Json) {
        match json {
            Json::Object(object) => {
                object.remove("declared");
                object.remove("heldTypes");
                object.values_mut().for_each(strip);
            }
            Json::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let source = movement("", "  n = 1\n  await sleep(1h)\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${n}\" }\n");
    let (first, mut world, mut parks) = parked_on_sleep(&source, &input(&source));
    let mut before = plain(&first);
    strip(&mut before);
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &ParkedState(wire(before)), Wake::Timer)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
    let second = plain(&parks.timers.pop().unwrap().state);
    assert_eq!(undeclared(), vec!["n".to_string()], "{second}");
    assert_eq!(declared(&second, "n"), Json::Null);
    assert_eq!(second.get("heldTypes"), None);
    let done = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source), &ParkedState(wire(second)), Wake::Timer)).unwrap();
    assert!(matches!(done, Outcome::Finished(_)), "{done:?}");
    assert_eq!(titles(&world), vec!["1"]);
}

/// Each kind of binding a run can hold at a park is keyed as the checker
/// keys it, so every saved name finds its declaration and its type.
#[test]
fn every_binding_kind_finds_its_type() {
    let later = "export function later(n: <number>) {\n  k = n + 1\n  await sleep(1h)\n  return k\n}\n";
    let library_catalog = CATALOG.replacen("\"credentials\": {},", &format!("\"credentials\": {{}},\n  \"files\": {{ \"lib/later\": {{ \"source\": {} }} }},", serde_json::to_string(later).unwrap()), 1);
    let cases: Vec<(&str, String, &str)> = vec![
        ("an assignment and the entry function's parameter", movement("", "  n = 1\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${n}\" }\n"), CATALOG),
        (
            "a called function's parameter and locals",
            movement_with("function wait(s: <text>) {\n  u = \"${s}!\"\n  await sleep(1h)\n  return u\n}\n", "  r = wait(\"a\")\n  write game-[:notes]-> { Title: r }\n"),
            CATALOG,
        ),
        ("a closure's parameter", movement("", "  f = (s: <text>) => {\n    await sleep(1h)\n    return s\n  }\n  r = f(\"a\")\n  write game-[:notes]-> { Title: r }\n"), CATALOG),
        ("a walk's hop alias", movement("", "  monster-[n:Lair]-> {\n    await sleep(1h)\n    write game-[:notes]-> { Title: n.Title }\n  }\n"), CATALOG),
        ("a binding inside an `if` arm", movement("", "  if (monster.Name == \"Dragon\") {\n    y = 2\n    await sleep(1h)\n    write game-[:notes]-> { Title: \"${y}\" }\n  }\n"), CATALOG),
        ("a library function's locals", movement("import { later } from \"lib/later\"\n", "  r = later(1)\n  write game-[:notes]-> { Title: \"${r}\" }\n"), library_catalog.as_str()),
        (
            "one name declared twice, in two arms: the one that ran",
            movement("", "  if (monster.Name == \"Wyrm\") {\n    y = 2\n    write game-[:notes]-> { Title: \"${y}\" }\n  } else {\n    y = \"two\"\n    await sleep(1h)\n    write game-[:notes]-> { Title: y }\n  }\n"),
            CATALOG,
        ),
    ];
    for (kind, source, catalog) in cases {
        let input = input(&source).catalog(Catalog::from_json(catalog).unwrap());
        assert_eq!(check(&source, &Catalog::from_json(catalog).unwrap(), LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect::<Vec<_>>(), vec![], "{kind}");
        let (mut world, mut parks) = (World::default(), Parks::default());
        let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input)).unwrap();
        assert!(matches!(parked, Outcome::Parked(_)), "{kind}: {parked:?}");
        let state = plain(&parks.timers.pop().unwrap_or_else(|| panic!("{kind}: no timer park")).state);
        every_name_is_declared_as_the_checker_lists(&state, &source, catalog);
    }
}

/// The catalog with `path` as a library of the project.
fn catalog_with_library(path: &str, source: &str) -> String {
    CATALOG.replacen("\"credentials\": {},", &format!("\"credentials\": {{}},\n  \"files\": {{ {}: {{ \"source\": {} }} }},", serde_json::to_string(path).unwrap(), serde_json::to_string(source).unwrap()), 1)
}

/// `slow`, a library function an arm runs: `w` declared at line 5, `v` at
/// line 7, both numbers, a park after each.
const ARMS_LIBRARY: &str = "export function slow() {\n\n\n\n  w = 1\n  await sleep(1h)\n  v = 2\n  await sleep(1h)\n  return \"${w}${v}\"\n}\n";

/// The root runs `slow` from `lib/arms` as an arm of `all`, beside
/// `quick`, which is `root_quick`'s body.
fn arms_root(quick_body: &str) -> String {
    format!(
        "import {{ world }} from adapters\nimport {{ slow }} from \"lib/arms\"\ngame = connect world\nfunction quick() {{\n{quick_body}}}\nfunction m(monster: <game-[:Monster]->>) {{\n  r = all(slow, quick)\n  write game-[:notes]-> {{ Title: \"${{r[0]}}+${{r[1]}}\" }}\n}}\nlisten to game-[:Monster]-> fire m\n"
    )
}

/// The run of `source` parked in the library arm, then resumed once and
/// parked again: both states.
fn parked_in_library_arm(source: &str) -> (Json, Json) {
    let catalog = catalog_with_library("lib/arms", ARMS_LIBRARY);
    let input = input(source).catalog(Catalog::from_json(&catalog).unwrap());
    assert_eq!(check(source, &Catalog::from_json(&catalog).unwrap(), LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect::<Vec<_>>(), vec![]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input)).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let first = parks.timers.pop().unwrap().state;
    let again = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input, &first, Wake::Timer)).unwrap();
    assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
    (plain(&first), plain(&parks.timers.pop().unwrap().state))
}

/// A library function an arm runs declares its names in the library: the
/// arm's scope is the library's code, whoever named it.
#[test]
fn a_library_function_run_as_an_arm_keys_its_names_in_the_library() {
    let source = arms_root("  return \"quick\"\n");
    let (first, _) = parked_in_library_arm(&source);
    assert_eq!(declared(&first, "w"), json!({ "at": [5, 3], "file": "lib/arms", "type": { "field": "number" } }));
}

/// The root declares `w` and `v` at the very places the library does, as
/// text: the library's values are saved with the library's place and type.
#[test]
fn a_same_place_same_name_in_the_root_does_not_lend_its_type_to_a_library_arm() {
    let source = arms_root("  w = \"root\"\n  x = \"x\"\n  v = \"root\"\n  return \"${w}${x}${v}\"\n");
    let (first, _) = parked_in_library_arm(&source);
    assert_eq!(declared(&first, "w"), json!({ "at": [5, 3], "file": "lib/arms", "type": { "field": "number" } }));
}

/// The same, through a resume: what the resumed arm declares is keyed in
/// the library too.
#[test]
fn a_library_arm_resumed_keys_its_names_in_the_library() {
    let source = arms_root("  return \"quick\"\n");
    let (_, second) = parked_in_library_arm(&source);
    assert_eq!(declared(&second, "w"), json!({ "at": [5, 3], "file": "lib/arms", "type": { "field": "number" } }));
    assert_eq!(declared(&second, "v"), json!({ "at": [7, 3], "file": "lib/arms", "type": { "field": "number" } }));
}

#[test]
fn a_same_place_same_name_in_the_root_does_not_lend_its_type_to_a_resumed_library_arm() {
    let source = arms_root("  w = \"root\"\n  x = \"x\"\n  v = \"root\"\n  return \"${w}${x}${v}\"\n");
    let (_, second) = parked_in_library_arm(&source);
    assert_eq!(declared(&second, "v"), json!({ "at": [7, 3], "file": "lib/arms", "type": { "field": "number" } }));
}

/// A name a program spells with a `#` (a parameter, backtick-quoted) is a
/// held name like any other: saved with its declaration.
#[test]
fn a_parameter_spelled_with_a_hash_is_saved_with_its_declaration() {
    let source = movement_with("function f(`#k`: <number>) {\n  await sleep(1h)\n  return `#k`\n}\n", "  r = f(1)\n  write game-[:notes]-> { Title: \"${r}\" }\n");
    let (state, _, _) = parked_on_sleep(&source, &input(&source));
    let state = plain(&state);
    assert_eq!(declared(&state, "#k")["type"], json!({ "field": "number" }), "{state}");
    every_name_is_declared_as_the_checker_lists(&state, &source, CATALOG);
}

/// A program may spell the engine's return slot (a backtick-quoted
/// parameter): the slot a held closure's call scope keeps then cannot be
/// told from the program's name, and withholds the marker.
#[test]
fn a_program_that_spells_the_return_slot_gets_no_marker_for_it() {
    const SPELLS_THE_SLOT: &str = "function z(`#return`: <number>) {\n  return 1\n}\n";
    const ADDER: &str = "function adder(k: <number>) {\n  g = (x: <number>) => { return x + k }\n  return g\n}\n";
    let source = movement_with(&format!("{SPELLS_THE_SLOT}{ADDER}"), "  f = adder(2)\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${f(1)}${z(1)}\" }\n");
    let (state, _, _) = parked_on_sleep(&source, &input(&source));
    let state = plain(&state);
    assert_eq!(state.get("heldTypes"), None, "{state}");
    assert_eq!(undeclared(), vec!["#return".to_string()]);
    // Where none does, the slot needs no declaration.
    let source = movement_with(ADDER, "  f = adder(2)\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${f(1)}\" }\n");
    let (state, _, _) = parked_on_sleep(&source, &input(&source));
    assert_eq!(plain(&state)["heldTypes"], json!(1));
}

/// A walk whose second round parks: the round's names are saved with their
/// own places, its hop alias with the walk head's.
#[test]
fn a_walk_round_that_parks_saves_its_names_with_their_places() {
    let source = movement("", "  monster-[n:Lair]-> {\n    u = n.Title\n    if (exists(n-[:Comments]->)) {\n      t = \"${u}!\"\n      await sleep(1h)\n      write game-[:notes]-> { Title: t }\n    }\n  }\n");
    let mut input = input(&source);
    input = input.catalog(Catalog::from_json(CATALOG).unwrap());
    assert_eq!(errors(&source), vec![]);
    let (mut world, mut parks) = (World { lair: vec!["note-1".into(), "note-2".into()], commented: vec!["note-2".into()], ..World::default() }, Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input)).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    assert_eq!(parks.timers.len(), 1, "one round parked");
    let state = plain(&parks.timers.pop().unwrap().state);
    assert_eq!(declared(&state, "u"), json!({ "at": [5, 5], "type": { "field": "text" } }));
    assert_eq!(declared(&state, "t"), json!({ "at": [7, 7], "type": { "field": "text" } }));
    assert_eq!(declared(&state, "n")["at"], json!([4, 3]));
    every_name_is_declared_as_the_checker_lists(&state, &source, CATALOG);
}

/// A closure's own name, which its body may call it by, is held in its
/// call's scope across a park, declared where the closure is written; the
/// name it is assigned to is declared by the assignment.
#[test]
fn a_closures_own_name_is_held_with_its_declaration() {
    let source = movement("", "  f = (s: <text>) => {\n    await sleep(1h)\n    return s\n  }\n  r = f(\"a\")\n  write game-[:notes]-> { Title: r }\n");
    let (state, _, _) = parked_on_sleep(&source, &input(&source));
    let state = plain(&state);
    let mut places: Vec<Json> = held_names(&state).into_iter().filter(|(n, _)| n == "f").map(|(_, d)| d["declared"]["at"].clone()).collect();
    places.sort_by_key(|at| at.to_string());
    places.dedup();
    assert_eq!(places, vec![json!([4, 3]), json!([4, 7])], "{state}");
    every_name_is_declared_as_the_checker_lists(&state, &source, CATALOG);
}

/// Nothing the firing run's text declared crosses into a fired run, whose
/// text may be another: a fire writes no declaration into its arguments,
/// and a fired run reads none out of them.
#[test]
fn a_fired_runs_arguments_carry_no_declaration_from_the_firing_text() {
    // Out: a closure's capture, typed by the firing text, sent alone.
    crate::run::with_bare_run("", |run| {
        use crate::bindings::{Binding, Scope};
        use std::rc::Rc;
        let captured = Scope::root();
        let declared = crate::bindings::Declared { file: crate::program::DeclaringFile::Root, at: (2, 3), written: crate::bindings::WrittenType::Saved(Some(json!({ "field": "number" }))) };
        captured.declare_at("k", Binding::Value(crate::env::ValueBinding { value: crate::js::Js::Number(1.0), trail: None, many: false }), Some(declared));
        let closure = Binding::Closure(Rc::new(crate::bindings::Closure {
            code: crate::flow::Code { ast: Rc::new(movement_parser::ast::ClosureExpression { params: vec![], return_type: None, body: vec![], span: movement_parser::ast::Span { start: movement_parser::ast::Loc { line: 1, col: 1 }, end: movement_parser::ast::Loc { line: 1, col: 1 } } }), path: "/statements/0/value/closure".into() },
            captured,
            self_name: None,
            file_name: None,
            by_reference: false,
        }));
        let list = Binding::Value(crate::env::ValueBinding { value: crate::js::Js::array(vec![crate::record::held(closure.clone())]), trail: None, many: false });
        for binding in [closure, list] {
            let sent = crate::env::json_of_js(&crate::park::serialize_standing_alone(run, &binding).unwrap());
            assert!(held_names(&sent).iter().all(|(_, d)| d.get("declared").is_none()), "{sent}");
            assert!(!sent.to_string().contains("declared"), "{sent}");
        }
    });
    // In: a fired run reads no declaration an argument carries, at any depth.
    let held = "function hold(f: <number>) {\n  g = (x: <number>) => { return x }\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"${g(1)}\" }\n}\n";
    let source = movement_with(held, "  x = 1\n");
    assert_eq!(errors(&source), vec![]);
    let mut asked = input(&source).function("hold");
    let closure = json!({
        "kind": "closure",
        "closure": "/statements/2/body/0/value/closure",
        "captured": { "k": { "kind": "value", "value": 1, "declared": { "at": [9, 9], "type": { "field": "text" } } } },
        "declared": { "at": [9, 9], "type": { "field": "text" } },
    });
    asked.args = Some(vec![wire(closure)]);
    let (mut world, mut parks) = (World::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &asked)).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let state = plain(&parks.timers.pop().unwrap().state);
    let k: Vec<Json> = held_names(&state).into_iter().filter(|(n, _)| n == "k").map(|(_, d)| d).collect();
    assert_eq!(k.len(), 1, "{state}");
    assert_eq!(k[0].get("declared"), None, "{state}");
    assert_eq!(declared(&state, "f")["at"], json!([3, 15]), "the parameter is declared by the fired text");
    assert_eq!(state.get("heldTypes"), None, "{state}");
}

/// Two systems named `crm`, the root's through `world` and the library's
/// through `other`: which instance each write went to.
#[derive(Default)]
struct TwoSystems {
    world: World,
    writes_on: Vec<String>,
}

impl Adapters for TwoSystems {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        let methods = ["createRecord", "updateRecord", "resolveEntity", "getFieldValue", "getRelated", "awaitKeys", "describe"].map(String::from).to_vec();
        ready(Ok(AdapterInstance { id: request.adapter_type.clone(), methods }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        if call.method == "createRecord" {
            self.writes_on.push(call.instance.clone());
        }
        self.world.call(AdapterCall { instance: "w".into(), ..call })
    }
}

/// A11 (verify only): a run parked inside a library function, resumed, still
/// writes through the library's own `crm`, not the root's of that name.
#[test]
fn a_library_function_resumed_writes_through_its_own_system_not_the_roots_of_that_name() {
    let source = "import { world } from adapters\nimport { slow } from \"lib/slow\"\ncrm = connect world\nfunction m(monster: <crm-[:Monster]->>) {\n  r = slow()\n}\nlisten to crm-[:Monster]-> fire m\n";
    let library = "import { other } from adapters\ncrm = connect other\nexport function slow() {\n  write crm-[:notes]-> { Title: \"before\" }\n  await sleep(1h)\n  write crm-[:notes]-> { Title: \"after\" }\n  return \"done\"\n}\n";
    let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
    catalog["adapters"]["other"] = catalog["adapters"]["world"].clone();
    catalog["files"] = json!({ "lib/slow": { "source": library } });
    let catalog = Catalog::from_json(&catalog.to_string()).unwrap();
    let problems: Vec<Problem> = check(source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![]);
    let event = Event::new("world", Data::map([("Name", Data::text("Dragon"))])).of_type("monster.slain").about("Monster", "m1");
    let input = RunInput::new(source, event, NOW).function("m").catalog(catalog);
    let (mut systems, mut parks) = (TwoSystems::default(), Parks::default());
    let parked = block_on(run(&mut Hosts::new().adapters(&mut systems).store(&mut parks), &input)).unwrap();
    assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
    let state = parks.timers.remove(0).state;
    let resumed = block_on(resume(&mut Hosts::new().adapters(&mut systems).store(&mut parks), &input, &state, Wake::Timer)).unwrap();
    assert!(matches!(resumed, Outcome::Finished(_)), "{resumed:?}");
    assert_eq!(systems.writes_on, vec!["other", "other"], "before the wait, then after the resume");
}

// ── a resume checks only the code that can still run ──

/// Each run parks under a catalog in which a stage is `a` or `b`, and
/// resumes under one in which it is `b` or `c`: a line that writes `a`, or
/// hands an old stage on, no longer checks.
mod relaxed {
    use super::*;

    const OLD: &str = r#"["a", "b"]"#;
    const NEW: &str = r#"["b", "c"]"#;

    /// The world's catalog with a `Stage` on a monster, a note and a ticket,
    /// and a plugin `grade` that takes one, each one of `options`.
    pub(super) fn staged(options: &str) -> String {
        let stage = format!(r#"{{ "kind": "enum", "options": {options} }}"#);
        let replaced = [
            (r#""Monster": { "properties": { "Name": "text","#.to_string(), format!(r#""Monster": {{ "properties": {{ "Stage": {stage}, "Name": "text","#)),
            (r#""Note": { "fields": { "Title": "text","#.to_string(), format!(r#""Note": {{ "fields": {{ "Stage": {stage}, "Title": "text","#)),
            (r#""Ticket": { "fields": { "Subject": "text" }"#.to_string(), format!(r#""Ticket": {{ "fields": {{ "Subject": "text", "Stage": {stage} }}"#)),
            (
                r#""plugins": {"#.to_string(),
                format!(r#""plugins": {{ "grade": {{ "args": ["q"], "requiredArgs": ["q"], "argTypes": {{ "q": {stage} }}, "priced": false, "output": {{ "kind": "value", "type": "text" }} }},"#),
            ),
        ];
        replaced.into_iter().fold(CATALOG.to_string(), |catalog, (from, to)| {
            assert!(catalog.contains(&from), "{from}");
            catalog.replacen(&from, &to, 1)
        })
    }

    fn staged_input(source: &str, options: &str, libraries: &[(&str, &str)]) -> RunInput {
        let mut catalog: Json = serde_json::from_str(&staged(options)).unwrap();
        if !libraries.is_empty() {
            catalog["files"] = libraries.iter().map(|(path, text)| (path.to_string(), json!({ "source": text }))).collect::<serde_json::Map<_, _>>().into();
        }
        let event = Event::new("world", Data::map([("Name", Data::text("Dragon")), ("Slayer", Data::text("Ada")), ("Stage", Data::text("a"))]))
            .of_type("monster.slain")
            .about("Monster", "m1");
        RunInput::new(source, event, NOW).function("m").catalog(Catalog::from_json(&catalog.to_string()).unwrap())
    }

    /// A stage plugin's answer.
    struct Graded;

    impl Modules for Graded {
        fn invoke(&mut self, _call: PluginCall) -> HostFuture<PluginReply> {
            ready(Ok(PluginReply { text: Some("graded".into()), ..PluginReply::default() }))
        }
    }

    /// The run of `source` parked under the old stages, its state, then
    /// resumed under the new.
    struct Resumed {
        state: ParkedState,
        outcome: Outcome,
        world: World,
    }

    pub(super) fn park(source: &str, libraries: &[(&str, &str)]) -> (ParkedState, World, Parks) {
        park_under(source, libraries, OLD)
    }

    fn park_under(source: &str, libraries: &[(&str, &str)], options: &str) -> (ParkedState, World, Parks) {
        let old = staged_input(source, options, libraries);
        let problems: Vec<Problem> = check(source, &old.catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
        assert_eq!(problems, vec![], "the program checks under the old stages");
        let (mut world, mut parks) = (World::default(), Parks::default());
        let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut Graded), &old)).unwrap();
        assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
        let state = parks.timers.remove(0).state;
        (state, world, parks)
    }

    fn resume_new(source: &str, libraries: &[(&str, &str)], state: &ParkedState, world: &mut World, parks: &mut Parks, dry_run: bool) -> Outcome {
        resume_under(source, libraries, NEW, (state, world, parks), dry_run)
    }

    fn resume_under(source: &str, libraries: &[(&str, &str)], options: &str, (state, world, parks): (&ParkedState, &mut World, &mut Parks), dry_run: bool) -> Outcome {
        let mut new = staged_input(source, options, libraries);
        new.dry_run = dry_run;
        block_on(resume(&mut Hosts::new().adapters(world).store(parks).modules(&mut Graded), &new, state, Wake::Timer)).unwrap()
    }

    fn resumed(source: &str) -> Resumed {
        resumed_with(source, &[], |state| state)
    }

    /// As `resumed`, the state changed by `edit` before the resume.
    fn resumed_with(source: &str, libraries: &[(&str, &str)], edit: impl FnOnce(Json) -> Json) -> Resumed {
        let (state, mut world, mut parks) = park(source, libraries);
        let state = ParkedState(wire(edit(plain(&state))));
        let outcome = resume_new(source, libraries, &state, &mut world, &mut parks, false);
        Resumed { state, outcome, world }
    }

    /// The refusal of a resume that failed its check.
    fn refusal(outcome: &Outcome) -> String {
        match outcome {
            Outcome::Failed(failure) if failure.code.as_deref() == Some("MOVENG_CHECK") => failure.message.clone(),
            other => panic!("not refused by its check: {other:?}"),
        }
    }

    /// A refusal's codes (`MOVENG_CHECK`'s lines, each its first word), or
    /// `runs` for a resume that went on.
    pub(super) fn refusal_or_runs(outcome: &Outcome) -> String {
        match outcome {
            Outcome::Finished(_) | Outcome::Parked(_) => "runs".into(),
            Outcome::Failed(failure) if failure.code.as_deref() == Some("MOVENG_CHECK") => {
                failure.message.lines().skip(1).filter_map(|line| line.split_whitespace().next()).collect::<Vec<_>>().join(" ")
            }
            other => format!("{other:?}"),
        }
    }

    fn went_on(outcome: &Outcome) {
        assert!(matches!(outcome, Outcome::Finished(_) | Outcome::Parked(_)), "{outcome:?}");
    }

    /// The log lines a run writes.
    #[derive(Default)]
    struct Logged(Vec<LogLine>);

    impl Trace for Logged {
        fn append(&mut self, _entries: Vec<Data>) -> HostFuture<()> {
            ready(Ok(()))
        }
        fn log(&mut self, line: LogLine) -> HostFuture<()> {
            self.0.push(line);
            ready(Ok(()))
        }
    }

    #[test]
    fn a_broken_line_already_passed_does_not_refuse_the_resume() {
        let source = movement("", "  write game-[:notes]-> { Title: \"first\", Stage: \"a\" }\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"second\" }\n");
        let Resumed { state, outcome, world } = resumed(&source);
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["first", "second"]);
        // The log says what the check forgave.
        let (_, mut world, mut parks) = park(&source, &[]);
        let mut logged = Logged::default();
        let new = staged_input(&source, NEW, &[]);
        went_on(&block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks).trace(&mut logged), &new, &state, Wake::Timer)).unwrap());
        let forgiven: Vec<&Json> = logged.0.iter().filter(|line| line.message.contains("forgave")).map(|line| &line.fields["forgiven"]).collect();
        assert_eq!(forgiven, vec![&json!([{ "code": "MOV_ENUM_UNKNOWN_VALUE", "line": 4 }])], "{:?}", logged.0.iter().map(|l| &l.message).collect::<Vec<_>>());
        // A rehearsal of the same resume checks the same.
        let (mut world, mut parks) = (World::default(), Parks::default());
        went_on(&resume_new(&source, &[], &state, &mut world, &mut parks, true));
    }

    /// `s` was read under the old stages, so it holds `a` or `b`, which
    /// `pick` takes; read afresh, it would be `b` or `c`, which it does not.
    /// (A held value's old type can only refuse where the code it meets
    /// can run again, as `a_function_called_twice_…` shows: a line the run
    /// has passed checked against the same text when it parked.)
    #[test]
    fn a_held_value_keeps_its_old_type_for_a_later_call() {
        let functions = "type S = <\"a\" | \"b\">\nfunction pick(x: <S>) {\n  return x\n}\n";
        let source = movement_with(functions, "  s = monster.Stage\n  await sleep(1h)\n  p = pick(s)\n  write game-[:notes]-> { Title: p }\n");
        let Resumed { outcome, .. } = resumed_with(&source, &[], |mut state| {
            state.as_object_mut().unwrap().remove("heldTypes");
            state
        });
        let refused = refusal(&outcome);
        assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 10)"), "the whole text check reads s afresh: {refused}");
        let Resumed { outcome, world, .. } = resumed(&source);
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["a"]);
    }

    /// A typed variable is set, held across a park and written into an
    /// option field after the resume: the declared type, not plain text, is
    /// what the resume's check reads for it, and the run writes the choice.
    #[test]
    fn a_typed_variable_held_across_a_park_is_written_into_an_option_field() {
        let functions = "type S = <\"a\" | \"b\">\n";
        let body = "  s: <S> = monster.Name == \"Dragon\" ? \"a\" : \"b\"\n  t: <game-[:Note]->.Stage> = s\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"typed\", Stage: s }\n  write game-[:notes]-> { Title: \"borrowed\", Stage: t }\n";
        let source = movement_with(functions, body);
        let (state, mut world, mut parks) = park_under(&source, &[], OLD);
        assert_eq!(titles(&world), Vec::<&str>::new());
        let outcome = resume_under(&source, &[], OLD, (&state, &mut world, &mut parks), false);
        assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
        assert_eq!(titles(&world), vec!["typed", "borrowed"]);
    }

    /// A typed variable that may be absent (`<S | null>`) is set, held across
    /// a park, and after the resume read through a null check: its saved type
    /// says it may be absent, so the resume's check takes the guard and the
    /// run writes the choice in one run and leaves the field out in the other.
    #[test]
    fn a_typed_variable_that_may_be_absent_is_held_across_a_park() {
        let functions = "type S = <\"a\" | \"b\">\n";
        let body = "  s: <S | null> = monster.Name == \"Dragon\" ? \"a\" : null\n  await sleep(1h)\n  if (s != null) {\n    write game-[:notes]-> { Title: \"set\", Stage: s }\n  } else {\n    write game-[:notes]-> { Title: \"absent\" }\n  }\n";
        let source = movement_with(functions, body);
        let (state, mut world, mut parks) = park_under(&source, &[], OLD);
        assert!(plain(&state).to_string().contains("\"s\""), "the run holds s");
        let outcome = resume_under(&source, &[], OLD, (&state, &mut world, &mut parks), false);
        assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
        assert_eq!(titles(&world).len(), 1, "{:?}", titles(&world));
    }

    /// The example of the 0.17 guide: a function whose declared return may
    /// be absent answers 42 for "Acme" and absent otherwise, and the
    /// caller's `?? 0` fills it.
    #[test]
    fn a_function_whose_return_may_be_absent_runs() {
        let functions = "function findScore(name: <text>): <number | null> {\n  if (name == \"Acme\") { return 42 }\n  return null\n}\n";
        let body = "  hit = findScore(\"Acme\")\n  miss = findScore(\"Other\")\n  write game-[:notes]-> { Title: \"${hit ?? 0}/${miss ?? 0}\" }\n  await sleep(1h)\n";
        let source = movement_with(functions, body);
        let (_, world, _) = park_under(&source, &[], OLD);
        assert_eq!(titles(&world), vec!["42/0"]);
    }

    /// `f` calls itself before its wait, so a park inside the inner call holds
    /// `v` in two frames, from one declaration. A real park saves both with
    /// one type (both read `v` under one catalog), so the state is edited to
    /// give one frame another type, the outer in one run and the inner in the
    /// next. `pick` takes exactly the stages the catalog has, so a frame whose
    /// `v` was saved as something else refuses the call: the checker has read
    /// the type of each frame, not one of them.
    #[test]
    fn a_declaration_held_twice_with_different_types_is_checked_against_both() {
        let functions = "type S = <\"b\" | \"c\">\nfunction pick(x: <S>) {\n  return x\n}\nfunction f(mo: <game-[:Monster]->>, n: <number>): <text> {\n  v = mo.Stage\n  if (n > 0) {\n    r = f(mo, n - 1)\n  }\n  await sleep(1h)\n  return pick(v)\n}\n";
        let source = movement_with(functions, "  one = f(monster, 1)\n  write game-[:notes]-> { Title: one }\n");
        let outer: &[&str] = &["frames", "1", "scopeChain", "1", "bindings", "v", "declared", "type", "field", "options"];
        let inner: &[&str] = &["scopeChain", "1", "bindings", "v", "declared", "type", "field", "options"];
        let edited = |path: &[&str]| {
            let (state, mut world, mut parks) = park_under(&source, &[], NEW);
            let mut json = plain(&state);
            let options = path.iter().fold(&mut json, |at, key| match key.parse::<usize>() {
                Ok(index) => &mut at[index],
                Err(_) => &mut at[*key],
            });
            assert_eq!(*options, json!(["b", "c"]), "the frame holds v as the catalog has it");
            *options = json!(["a", "b"]);
            resume_under(&source, &[], NEW, (&ParkedState(wire(json)), &mut world, &mut parks), false)
        };
        let (state, mut world, mut parks) = park_under(&source, &[], NEW);
        // The outer call's own wait comes next, so it parks again.
        went_on(&resume_under(&source, &[], NEW, (&state, &mut world, &mut parks), false));
        for (frame, path) in [("outer", outer), ("inner", inner)] {
            let refused = refusal(&edited(path));
            assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 13)"), "the {frame} frame's v was saved as a or b: {refused}");
        }
    }

    #[test]
    fn a_broken_line_still_ahead_refuses_the_resume() {
        let source = movement("", "  await sleep(1h)\n  write game-[:notes]-> { Title: \"later\", Stage: \"a\" }\n");
        let refused = refusal(&resumed(&source).outcome);
        assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 5)"), "{refused}");
    }

    const HELPER: &str = "function helper() {\n  write game-[:notes]-> { Title: \"helped\", Stage: \"a\" }\n}\n";

    #[test]
    fn a_broken_helper_called_only_before_the_wait_does_not_refuse() {
        let source = movement_with(HELPER, "  helper()\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"after\" }\n");
        let Resumed { outcome, world, .. } = resumed(&source);
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["helped", "after"]);
    }

    #[test]
    fn a_broken_helper_called_again_after_the_wait_refuses() {
        let source = movement_with(HELPER, "  helper()\n  await sleep(1h)\n  helper()\n");
        let refused = refusal(&resumed(&source).outcome);
        assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 4)"), "{refused}");
    }

    /// A backtick quoted name is one name: the call after the wait keeps the
    /// function able to run, so its broken line refuses.
    #[test]
    fn a_broken_backtick_named_helper_called_after_the_wait_refuses() {
        let helper = "function `Log Lead`() {\n  write game-[:notes]-> { Title: \"helped\", Stage: \"a\" }\n}\n";
        let source = movement_with(helper, "  a = 1\n  await sleep(1h)\n  `Log Lead`()\n");
        let refused = refusal(&resumed(&source).outcome);
        assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 4)"), "{refused}");
    }

    /// The `if` ran once and took its first arm: the other arm's broken
    /// line can never run, so it is forgiven; in a function called again
    /// after the wait it can, so it refuses.
    #[test]
    fn a_broken_line_in_the_untaken_arm_of_the_waiting_if() {
        let arms = "  if (monster.Name == \"Dragon\") {\n    await sleep(1h)\n    write game-[:notes]-> { Title: \"then\" }\n  } else {\n    write game-[:notes]-> { Title: \"else\", Stage: \"a\" }\n  }\n";
        let Resumed { outcome, world, .. } = resumed(&movement("", arms));
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["then"]);
        let f = format!("function f(monster: <game-[:Monster]->>) {{\n{arms}}}\n");
        let refused = refusal(&resumed(&movement_with(&f, "  f(monster)\n  f(monster)\n")).outcome);
        assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 8)"), "{refused}");
    }

    /// `f` parks in its first call; its second call reads the stage afresh,
    /// so `v` may be `c` there, which `pick` does not take.
    #[test]
    fn a_function_called_twice_checks_the_second_calls_fresh_values() {
        let functions = "type S = <\"a\" | \"b\">\nfunction pick(x: <S>) {\n  return x\n}\nfunction f(mo: <game-[:Monster]->>) {\n  v = mo.Stage\n  await sleep(1h)\n  return pick(v)\n}\n";
        let source = movement_with(functions, "  one = f(monster)\n  two = f(monster)\n  write game-[:notes]-> { Title: \"${one}${two}\" }\n");
        let refused = refusal(&resumed(&source).outcome);
        assert!(refused.contains("(line 10)"), "pick(v), v a or b or c: {refused}");
    }

    const TICKET: &str = "  t = write game-[:tickets]-> { Subject: \"s\", Stage: \"a\" }\n  await sleep(1h)\n";

    #[test]
    fn a_held_record_whose_line_broke_refuses_when_later_code_names_it() {
        let source = movement("", &format!("{TICKET}  write game-[:notes]-> {{ Title: t.Subject }}\n"));
        let refused = refusal(&resumed(&source).outcome);
        assert!(refused.contains("(line 4)"), "the line that made the ticket: {refused}");
    }

    /// A record a write to the system made is saved live: its type is worked
    /// out again from the text, so the later line that names it needs no
    /// whole text check, and the broken passed line is forgiven.
    #[test]
    fn a_held_record_a_write_made_resumes_past_a_broken_line_under_the_relaxed_check() {
        let source = movement(
            "",
            "  write game-[:notes]-> { Title: \"first\", Stage: \"a\" }\n  t = write game-[:tickets]-> { Subject: \"s\" }\n  await sleep(1h)\n  write game-[:notes]-> { Title: t.Subject }\n",
        );
        let (state, mut world, mut parks) = park(&source, &[]);
        let mut logged = Logged::default();
        let new = staged_input(&source, NEW, &[]);
        let outcome = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks).trace(&mut logged), &new, &state, Wake::Timer)).unwrap();
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["first", "s"]);
        let forgiven: Vec<&Json> = logged.0.iter().filter(|line| line.message.contains("forgave")).map(|line| &line.fields["forgiven"]).collect();
        assert_eq!(forgiven, vec![&json!([{ "code": "MOV_ENUM_UNKNOWN_VALUE", "line": 4 }])], "{:?}", logged.0.iter().map(|l| &l.message).collect::<Vec<_>>());
        assert!(!logged.0.iter().any(|line| line.message.contains("the whole text was checked")), "{:?}", logged.0.iter().map(|l| &l.message).collect::<Vec<_>>());
    }

    #[test]
    fn a_held_record_whose_line_broke_resumes_when_nothing_names_it() {
        let source = movement("", &format!("{TICKET}  write game-[:notes]-> {{ Title: \"done\" }}\n"));
        let Resumed { outcome, world, .. } = resumed(&source);
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["done"]);
    }

    /// The closure is written in a past line, and nothing after the wait
    /// names it; the run still holds it, so its body is checked.
    #[test]
    fn an_error_inside_a_held_closure_refuses() {
        let source = movement("", "  g = (x: <text>) => {\n    write game-[:notes]-> { Title: x, Stage: \"a\" }\n  }\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"done\" }\n");
        let refused = refusal(&resumed(&source).outcome);
        assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 5)"), "{refused}");
    }

    const PASSED: &str = "  write game-[:notes]-> { Title: \"first\", Stage: \"a\" }\n  d = { a: monster, b: 1 }\n  await sleep(1h)\n";

    #[test]
    fn a_state_without_saved_types_gets_the_whole_text_check() {
        let source = movement("", "  write game-[:notes]-> { Title: \"first\", Stage: \"a\" }\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"second\" }\n");
        let Resumed { outcome, .. } = resumed_with(&source, &[], |mut state| {
            state.as_object_mut().unwrap().remove("heldTypes").expect("the park saved its types");
            state
        });
        let refused = refusal(&outcome);
        assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 4)"), "{refused}");
        assert!(!refused.contains("the whole text was checked"), "{refused}");
    }

    #[test]
    fn a_held_value_with_no_saved_type_that_later_code_names_gets_the_whole_text_check() {
        let source = movement("", &format!("{PASSED}  write game-[:notes]-> {{ Title: \"${{d.b}}\" }}\n"));
        let refused = refusal(&resumed(&source).outcome);
        assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 4)"), "{refused}");
        assert!(refused.contains("\n  the whole text was checked, because the run holds `d` and its type could not be saved"), "{refused}");
    }

    #[test]
    fn a_backtick_named_held_value_with_no_saved_type_named_ahead_gets_the_whole_text_check() {
        let passed = PASSED.replace("  d = ", "  `the deal` = ");
        let source = movement("", &format!("{passed}  write game-[:notes]-> {{ Title: \"${{`the deal`.b}}\" }}\n"));
        let refused = refusal(&resumed(&source).outcome);
        assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 4)"), "{refused}");
        assert!(refused.contains("\n  the whole text was checked, because the run holds `the deal` and its type could not be saved"), "{refused}");
    }

    /// A newer release may save a type this one cannot read: it counts as
    /// unsaved, never as a lost type that ends the run.
    fn with_an_unreadable_saved_type(mut state: Json) -> Json {
        fn edit(json: &mut Json) {
            match json {
                Json::Object(object) => {
                    if let Some(Json::Object(binding)) = object.get_mut("s")
                        && let Some(declared) = binding.get_mut("declared")
                    {
                        declared["type"] = json!({ "field": { "kind": "a kind from a newer release" } });
                    }
                    object.values_mut().for_each(edit);
                }
                Json::Array(items) => items.iter_mut().for_each(edit),
                _ => {}
            }
        }
        edit(&mut state);
        state
    }

    #[test]
    fn a_saved_type_this_release_cannot_read_counts_as_unsaved() {
        let named = movement("", "  write game-[:notes]-> { Title: \"first\", Stage: \"a\" }\n  s = monster.Name\n  await sleep(1h)\n  write game-[:notes]-> { Title: s }\n");
        let (state, _, _) = park(&named, &[]);
        assert_eq!(declared(&plain(&state), "s")["type"], json!({ "field": "text" }), "the park saved a readable type to edit");
        let refused = refusal(&resumed_with(&named, &[], with_an_unreadable_saved_type).outcome);
        assert!(refused.contains("MOV_ENUM_UNKNOWN_VALUE (line 4)"), "{refused}");
        assert!(refused.contains("\n  the whole text was checked, because the run holds `s` and its type could not be saved"), "{refused}");
        assert!(!refused.contains("MOV_RESUME_LOST_TYPE"), "{refused}");
        // Named ahead, with nothing broken: the whole text check passes.
        let clean = movement("", "  s = monster.Name\n  await sleep(1h)\n  write game-[:notes]-> { Title: s }\n");
        let Resumed { outcome, world, .. } = resumed_with(&clean, &[], with_an_unreadable_saved_type);
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["Dragon"]);
        // Named by nothing ahead: skipped, and the passed line is forgiven.
        let unnamed = movement("", "  write game-[:notes]-> { Title: \"first\", Stage: \"a\" }\n  s = monster.Name\n  await sleep(1h)\n  write game-[:notes]-> { Title: \"second\" }\n");
        let Resumed { outcome, world, .. } = resumed_with(&unnamed, &[], with_an_unreadable_saved_type);
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["first", "second"]);
    }

    #[test]
    fn a_held_value_with_no_saved_type_that_nothing_names_does_not() {
        let source = movement("", &format!("{PASSED}  write game-[:notes]-> {{ Title: \"second\" }}\n"));
        let Resumed { outcome, world, .. } = resumed(&source);
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["first", "second"]);
    }

    #[test]
    fn a_race_arm_resumes_past_a_broken_earlier_line() {
        let body = "  write game-[:notes]-> { Title: \"first\", Stage: \"a\" }\n  r = race(\n    () => {\n      await sleep(1m)\n      return \"slept\"\n    },\n    () => {\n      await sleep(1h)\n      return \"later\"\n    },\n  )\n  write game-[:notes]-> { Title: \"${coalesce(r[0], \"-\")}\" }\n";
        let source = movement("", body);
        let Resumed { outcome, world, .. } = resumed(&source);
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["first", "slept"]);
    }

    const LIBRARY: &str = "import { grade } from plugins\nexport function slow() {\n  g = grade(\"a\")\n  await sleep(1h)\n  return \"done\"\n}\n";

    #[test]
    fn a_run_parked_in_a_library_function_resumes_past_a_broken_library_line() {
        let source = "import { world } from adapters\nimport { slow } from \"lib/slow\"\ngame = connect world\nfunction m(monster: <game-[:Monster]->>) {\n  r = slow()\n  write game-[:notes]-> { Title: r }\n}\nlisten to game-[:Monster]-> fire m\n";
        let libraries = [("lib/slow", LIBRARY)];
        // The library's line checks no longer: the whole text check refuses it.
        let Resumed { outcome, .. } = resumed_with(source, &libraries, |mut state| {
            state.as_object_mut().unwrap().remove("heldTypes");
            state
        });
        refusal(&outcome);
        let Resumed { outcome, world, .. } = resumed_with(source, &libraries, |state| state);
        went_on(&outcome);
        assert_eq!(titles(&world), vec!["done"]);
        // The log says whose file the forgiven line is in, and its line there.
        let (state, mut world, mut parks) = park(source, &libraries);
        let mut logged = Logged::default();
        let new = staged_input(source, NEW, &libraries);
        went_on(&block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks).modules(&mut Graded).trace(&mut logged), &new, &state, Wake::Timer)).unwrap());
        let forgiven: Vec<&Json> = logged.0.iter().filter(|line| line.message.contains("forgave")).flat_map(|line| line.fields["forgiven"].as_array().unwrap()).collect();
        assert_eq!(forgiven, vec![&json!({ "code": "MOV_ENUM_UNKNOWN_VALUE", "file": "lib/slow", "line": 3 })], "{:?}", logged.0);
    }
}

/// A12 (settle the scope, no change): `due` is read off the monster while
/// its `CloseDate` is text; the run waits; the system now says it is a date.
/// Each construct after the wait meets `due` (saved as text) beside the
/// fresh date. The whole text check types `due` afresh (a date); the relaxed
/// check keeps the type it was saved with (text). Each row: what each check
/// answers, as a refusal's code or `runs`.
mod held_type_scope {
    use super::relaxed::refusal_or_runs;
    use super::*;

    fn catalog(close_date: &str) -> Catalog {
        let from = r#""Monster": { "properties": { "Name": "text","#;
        assert!(CATALOG.contains(from));
        Catalog::from_json(&CATALOG.replacen(from, &format!(r#""Monster": {{ "properties": {{ "CloseDate": "{close_date}", "Name": "text","#), 1)).unwrap()
    }

    fn input(source: &str, close_date: &str) -> RunInput {
        let value = if close_date == "number" { Data::Number(5.0) } else { Data::text("2026-01-01") };
        let event = Event::new("world", Data::map([("Name", Data::text("Dragon")), ("CloseDate", value)])).of_type("monster.slain").about("Monster", "m1");
        RunInput::new(source, event, NOW).function("m").catalog(catalog(close_date))
    }

    /// The outcome of the resume under the date catalog, with the state as
    /// saved (`relaxed`) or with its types taken away (the whole text check).
    fn resumed(source: &str, old: &str, relaxed: bool) -> String {
        let (mut world, mut parks) = (World::default(), Parks::default());
        let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(source, old))).unwrap();
        assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
        let mut state = plain(&parks.timers.remove(0).state);
        if !relaxed {
            state.as_object_mut().unwrap().remove("heldTypes").expect("the park saved its types");
        }
        let outcome = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(source, "date"), &ParkedState(wire(state)), Wake::Timer)).unwrap();
        refusal_or_runs(&outcome)
    }

    const ROWS: &[(&str, &str, &str, &str, &str, &str)] = &[
        // (construct, `CloseDate` when the run parked, the code after the
        // wait, functions, whole, relaxed). Arithmetic on text is refused
        // before any park, so its row parks with a number.
        ("equality", "text", "  if (monster.CloseDate != due) {\n    write game-[:notes]-> { Title: \"changed\" }\n  }\n", "", "runs", "MOV_COMPARE_TYPE_MISMATCH"),
        ("ordered comparison", "text", "  if (monster.CloseDate < due) {\n    write game-[:notes]-> { Title: \"earlier\" }\n  }\n", "", "runs", "MOV_COMPARE_TYPE_MISMATCH"),
        ("arithmetic", "number", "  later = due + 1\n", "", "MOV_ARITH_NON_NUMERIC", "runs"),
        ("arithmetic with the fresh value", "number", "  later = due + monster.CloseDate\n", "", "MOV_ARITH_NON_NUMERIC", "MOV_ARITH_NON_NUMERIC"),
        ("a typed parameter", "number", "  d = takes(due)\n", "function takes(d: <number>) {\n  return d\n}\n", "MOV_CALL_ARG_TYPE", "runs"),
    ];

    #[test]
    fn a_held_value_saved_under_an_older_field_type() {
        let mut found = Vec::new();
        for (construct, old, after, functions, _, _) in ROWS {
            let source = movement_with(functions, &format!("  due = monster.CloseDate\n  await sleep(1h)\n{after}"));
            found.push(format!("{construct}: whole {}, relaxed {}", resumed(&source, old, false), resumed(&source, old, true)));
        }
        let expected: Vec<String> = ROWS.iter().map(|(construct, _, _, _, whole, relaxed)| format!("{construct}: whole {whole}, relaxed {relaxed}")).collect();
        assert_eq!(found, expected);
    }
}

/// `waiting_fires`: a parked run's `fire` statements the run can still reach,
/// held to the project's current text. Each state here is a real park's; where
/// a fire stands before the wait (which the typed hosts cannot run, as they
/// serve no `runs.fire`) the run parked a text with an assignment in its place,
/// and the saved text it is asked about has the fire there (the state names
/// its position by statement, not by text).
mod waiting_fires {
    use super::relaxed::{park, staged};
    use super::*;

    const DECIDE_FN: &str = "function Decide(name: <text>) {\n  x = 1\n}\n";

    /// Where `marker` first stands in `source`, as (line, column), 1 based.
    fn place(source: &str, marker: &str) -> Json {
        let start = source.find(marker).unwrap_or_else(|| panic!("{marker} is not in the text"));
        let before = &source[..start];
        let line = before.matches('\n').count() + 1;
        let col = start - before.rfind('\n').map_or(0, |at| at + 1) + 1;
        json!([line, col])
    }

    fn entry(id: &str, saved: &str, state: &ParkedState, own: Option<&str>) -> Json {
        json!({ "id": id, "source": saved, "movementName": "m", "libraries": {}, "state": state.0, "own": own })
    }

    fn ask(runs: Vec<Json>) -> Json {
        crate::waiting_fires::waiting_fires(&json!({ "catalog": serde_json::from_str::<Json>(&staged(NEW_STAGES)).unwrap(), "runs": runs }))
    }

    const NEW_STAGES: &str = r#"["b", "c"]"#;

    /// The run of `parked_text` parked, and what `saved` (the same text with
    /// a fire in a slot the parked one has an assignment in) says of it.
    fn waiting(parked_text: &str) -> ParkedState {
        park(parked_text, &[]).0
    }

    fn findings(answer: &Json) -> &Vec<Json> {
        answer["findings"].as_array().unwrap_or_else(|| panic!("{answer}"))
    }

    #[test]
    fn a_fire_after_the_wait_is_reported_when_its_function_is_gone() {
        let source = movement_with(DECIDE_FN, "  a = 1\n  await sleep(1h)\n  fire Decide(monster.Name)\n");
        let state = waiting(&source);
        let gone = movement_with("", "  a = 1\n  await sleep(1h)\n  fire Decide(monster.Name)\n");
        let answer = ask(vec![entry("r1", &source, &state, Some(&gone))]);
        assert_eq!(findings(&answer).len(), 1, "{answer}");
        let finding = &findings(&answer)[0];
        assert_eq!((&finding["fails"], &finding["function"], &finding["runs"]), (&json!("MOVENG_FIRE_MISSING"), &json!("Decide"), &json!(["r1"])), "{answer}");
        assert_eq!(finding["at"], place(&source, "fire Decide"));
        assert_eq!((&answer["compared"], &answer["unjudged"]), (&json!(1), &json!(0)));
    }

    #[test]
    fn a_fire_before_the_wait_is_not_reported() {
        let parked = movement_with(DECIDE_FN, "  a = 1\n  await sleep(1h)\n  b = 2\n");
        let state = waiting(&parked);
        let saved = movement_with(DECIDE_FN, "  fire Decide(monster.Name)\n  await sleep(1h)\n  b = 2\n");
        let gone = movement_with("", "  fire Decide(monster.Name)\n  await sleep(1h)\n  b = 2\n");
        let answer = ask(vec![entry("r1", &saved, &state, Some(&gone))]);
        assert_eq!((findings(&answer).len(), &answer["compared"], &answer["unjudged"]), (0, &json!(0), &json!(0)), "{answer}");
    }

    #[test]
    fn a_fire_in_an_if_arm_the_run_did_not_take_is_not_reported() {
        // The `if` is before the wait: the run took one arm and is past the
        // whole statement, so neither arm's fire can run again.
        let parked = movement_with(DECIDE_FN, "  if (monster.Name == \"Dragon\") {\n    a = 1\n  } else {\n    b = 1\n  }\n  await sleep(1h)\n  c = 1\n");
        let state = waiting(&parked);
        let body = "  if (monster.Name == \"Dragon\") {\n    fire Decide(\"then\")\n  } else {\n    fire Decide(\"else\")\n  }\n  await sleep(1h)\n  c = 1\n";
        let (saved, gone) = (movement_with(DECIDE_FN, body), movement_with("", body));
        let answer = ask(vec![entry("r1", &saved, &state, Some(&gone))]);
        assert_eq!((findings(&answer).len(), &answer["compared"], &answer["unjudged"]), (0, &json!(0), &json!(0)), "{answer}");
    }

    /// Where the wait is inside an arm, the `if` ran once and chose that arm:
    /// the sibling arm's fire can never run.
    #[test]
    fn a_fire_in_the_untaken_sibling_arm_of_the_waiting_if_is_not_reported() {
        let body = "  if (monster.Name == \"Dragon\") {\n    await sleep(1h)\n    fire Decide(\"then\")\n  } else {\n    fire Decide(\"else\")\n  }\n";
        let source = movement_with(DECIDE_FN, body);
        let state = waiting(&source);
        let gone = movement_with("", body);
        let answer = ask(vec![entry("r1", &source, &state, Some(&gone))]);
        let at: Vec<&Json> = findings(&answer).iter().map(|f| &f["at"]).collect();
        assert_eq!(at, vec![&place(&source, "fire Decide(\"then\")")], "{answer}");
    }

    /// The same `if` in a function the run calls again after the wait: the
    /// next call may take the other arm.
    #[test]
    fn a_fire_in_the_untaken_arm_of_an_if_in_a_function_called_again_is_reported() {
        let functions = format!("{DECIDE_FN}function f(monster: <game-[:Monster]->>) {{\n  if (monster.Name == \"Dragon\") {{\n    await sleep(1h)\n    fire Decide(\"then\")\n  }} else {{\n    fire Decide(\"else\")\n  }}\n}}\n");
        let body = "  f(monster)\n  f(monster)\n";
        let source = movement_with(&functions, body);
        let state = waiting(&source);
        let gone = movement_with(&functions.replace(DECIDE_FN, ""), body);
        let answer = ask(vec![entry("r1", &source, &state, Some(&gone))]);
        let at: Vec<&Json> = findings(&answer).iter().map(|f| &f["at"]).collect();
        assert_eq!(at, vec![&place(&source, "fire Decide(\"then\")"), &place(&source, "fire Decide(\"else\")")], "{answer}");
    }

    #[test]
    fn a_fire_inside_a_loop_body_is_reported() {
        // The body is entered again, so a fire before its wait can still run.
        let parked = movement_with(DECIDE_FN, "  r = map([1, 2], (x) => {\n    y = x\n    await sleep(1h)\n    return y\n  })\n");
        let state = waiting(&parked);
        let saved = movement_with(DECIDE_FN, "  r = map([1, 2], (x) => {\n    fire Decide(\"loop\")\n    await sleep(1h)\n    return x\n  })\n");
        let gone = movement_with("", "  r = map([1, 2], (x) => {\n    fire Decide(\"loop\")\n    await sleep(1h)\n    return x\n  })\n");
        let answer = ask(vec![entry("r1", &saved, &state, Some(&gone))]);
        let at: Vec<&Json> = findings(&answer).iter().map(|f| &f["at"]).collect();
        assert_eq!(at, vec![&place(&saved, "fire Decide(\"loop\")")], "{answer}");
    }

    #[test]
    fn a_fire_inside_a_backtick_named_function_called_after_the_wait_is_reported() {
        let functions = format!("{DECIDE_FN}function `Hand On`(n: <text>) {{\n  fire Decide(n)\n}}\n");
        let body = "  a = 1\n  await sleep(1h)\n  `Hand On`(monster.Name)\n";
        let source = movement_with(&functions, body);
        let state = waiting(&source);
        let gone = movement_with("function `Hand On`(n: <text>) {\n  fire Decide(n)\n}\n", body);
        let answer = ask(vec![entry("r1", &source, &state, Some(&gone))]);
        let at: Vec<&Json> = findings(&answer).iter().map(|f| &f["at"]).collect();
        assert_eq!(at, vec![&place(&source, "fire Decide(n)")], "{answer}");
    }

    #[test]
    fn two_runs_with_the_same_mismatch_share_one_finding() {
        let source = movement_with(DECIDE_FN, "  a = 1\n  await sleep(1h)\n  fire Decide(monster.Name)\n");
        let (one, two) = (waiting(&source), waiting(&source));
        let gone = movement_with("", "  a = 1\n  await sleep(1h)\n  fire Decide(monster.Name)\n");
        // r1 waits at two places, so it is asked twice; r2 once.
        let answer = ask(vec![entry("r1", &source, &one, Some(&gone)), entry("r2", &source, &two, Some(&gone)), entry("r1", &source, &one, Some(&gone))]);
        assert_eq!(findings(&answer).len(), 1, "{answer}");
        assert_eq!(findings(&answer)[0]["runs"], json!(["r1", "r2"]));
        assert_eq!((&answer["compared"], &answer["unjudged"]), (&json!(3), &json!(0)));
    }

    #[test]
    fn a_state_the_engine_cannot_follow_reports_every_fire_of_the_text() {
        let source = movement_with(DECIDE_FN, "  fire Decide(\"first\")\n  await sleep(1h)\n  fire Decide(\"second\")\n");
        let parked = movement_with(DECIDE_FN, "  a = 1\n  await sleep(1h)\n  fire Decide(\"second\")\n");
        // A call the address names with no frame for it: the analysis cannot
        // follow it, though nothing a resume refuses up front is wrong with
        // the state (a frame of an unknown kind is, so it is not compared).
        let mut state = plain(&waiting(&parked));
        state["address"] = json!("s1.c0.s0");
        let state = ParkedState(wire(state));
        let gone = movement_with("", "  fire Decide(\"first\")\n  await sleep(1h)\n  fire Decide(\"second\")\n");
        let answer = ask(vec![entry("r1", &source, &state, Some(&gone))]);
        assert_eq!(findings(&answer).len(), 2, "{answer}");
    }

    #[test]
    fn a_state_without_saved_types_is_still_compared() {
        let source = movement_with(DECIDE_FN, "  s = monster.Name\n  await sleep(1h)\n  fire Decide(s)\n");
        let mut raw = plain(&waiting(&source));
        raw.as_object_mut().unwrap().remove("heldTypes");
        fn strip(value: &mut Json) {
            match value {
                Json::Object(members) => {
                    members.remove("declared");
                    members.values_mut().for_each(strip);
                }
                Json::Array(items) => items.iter_mut().for_each(strip),
                _ => {}
            }
        }
        strip(&mut raw);
        let state = ParkedState(wire(raw));
        // The current Decide takes a number: what the run holds is text.
        let current = movement_with("function Decide(name: <number>) {\n  x = 1\n}\n", "  s = monster.Name\n  await sleep(1h)\n  fire Decide(s)\n");
        let answer = ask(vec![entry("r1", &source, &state, Some(&current))]);
        assert_eq!(findings(&answer).len(), 1, "{answer}");
        assert_eq!(findings(&answer)[0]["fails"], json!("MOVENG_FIRE_MISFIT"));
    }

    #[test]
    fn a_run_whose_text_has_no_fire_asks_the_checker_nothing() {
        let source = movement_with(DECIDE_FN, "  a = 1\n  await sleep(1h)\n  b = 2\n");
        let state = waiting(&source);
        let answer = ask(vec![entry("r1", &source, &state, Some(&source))]);
        assert_eq!(answer, json!({ "findings": [], "compared": 0, "unjudged": 0, "skipped": 0 }));
    }
}

/// What a run of `m` with `functions` declared and `body` ends as: the notes
/// it wrote, or the message it failed with.
fn wrote_or_failed(functions: &str, body: &str) -> Result<Vec<String>, String> {
    // The checker may already refuse the value; the engine judges it again, as a host that skips the check would meet it.
    let source = movement_with(functions, body);
    let (mut world, mut parks) = (World::default(), Parks::default());
    match block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&source))).unwrap() {
        Outcome::Finished(_) => Ok(titles(&world).into_iter().map(String::from).collect()),
        Outcome::Failed(failure) => Err(failure.message),
        other => panic!("{other:?}"),
    }
}

/// `graph<Dl>` of `type Dl = <Deal>` builds the node as `graph<Deal>` does.
#[test]
fn a_graph_of_an_alias_of_a_node_is_built_as_the_node() {
    let nodes = "node Deal {\n  name: <text>\n}\ntype Dl = <Deal>\n";
    for written in ["Deal", "Dl"] {
        let body = format!("  d = graph<{written}> {{ name: \"a\" }}\n  write game-[:notes]-> {{ Title: d.name }}\n");
        assert_eq!(wrote_or_failed(nodes, &body), Ok(vec!["a".to_string()]), "{written}");
    }
}

/// A built graph's field typed by `type Score = <number | null>` is judged
/// as `<number | null>` in place: a value of another kind is refused, and
/// none at all is no misfit.
#[test]
fn a_built_graph_judges_a_field_typed_by_an_alias_as_its_type_in_place() {
    let build = "function build(v: <json>) {\n  return graph<D> { ...v }\n}\n";
    let in_place = format!("node D {{\n  Name: <number | null>\n}}\n{build}");
    let aliased = format!("type Score = <number | null>\nnode D {{\n  Name: <Score>\n}}\n{build}");
    let given = [("a wrong kind", "  d = build({ Name: monster.Name })\n"), ("a right kind", "  d = build({ Name: 3 })\n"), ("none", "  d = build({ })\n")];
    for (what, built) in given {
        let body = format!("{built}  write game-[:notes]-> {{ Title: \"built\" }}\n");
        let (place, alias) = (wrote_or_failed(&in_place, &body), wrote_or_failed(&aliased, &body));
        assert_eq!(alias, place, "{what}");
        assert_eq!(place.is_err(), what == "a wrong kind", "{what}: {place:?}");
    }
}

// ── a run paused inside a write's refusal handler (0.17.1) ──

/// A refusal handler is its write's one branch, `b0`: a run that parks in
/// it resumes there, the refused write behind it, never sent again.
mod handler_resume {
    use super::*;

    /// The world's catalog, a note declaring the refusal `LegalHold { Rule }`.
    fn catalog() -> String {
        let at = r#""supportsInPlaceUpdate": true,"#;
        assert!(CATALOG.contains(at));
        CATALOG.replacen(at, &format!(r#"{at} "refusals": {{ "Note": [{{ "kind": "LegalHold", "fields": {{ "Rule": "text" }} }}] }},"#), 1)
    }

    fn input(source: &str) -> RunInput {
        super::input(source).catalog(Catalog::from_json(&catalog()).unwrap())
    }

    fn clean(source: &str) {
        let problems: Vec<Problem> = check(source, &Catalog::from_json(&catalog()).unwrap(), LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
        assert_eq!(problems, vec![], "{source}");
    }

    /// The module calls that name the note `title`, of any method.
    fn naming(world: &World, title: &str) -> usize {
        world.calls.iter().filter(|(_, args)| format!("{args:?}").contains(&format!("{title:?}"))).count()
    }

    /// The `createRecord` calls that make the note `title`.
    fn creates(world: &World, title: &str) -> usize {
        world.calls.iter().filter(|(method, args)| method == "createRecord" && args.get("fields").and_then(|f| f.get("Title")).and_then(Data::as_text) == Some(title)).count()
    }

    /// The run of `source`, the world refusing a note titled "held", parked
    /// on its one timer.
    fn parked(source: &str) -> (TimerPark, World, Parks) {
        clean(source);
        let (mut world, mut parks) = (World { held: vec!["held".into()], ..World::default() }, Parks::default());
        let parked = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(source))).unwrap();
        assert!(matches!(parked, Outcome::Parked(_)), "{parked:?}");
        assert_eq!(parks.timers.len(), 1, "{:?}", parks.timers.iter().map(|t| &t.address).collect::<Vec<_>>());
        let timer = parks.timers.pop().unwrap();
        (timer, world, parks)
    }

    /// `timer` woken, the run going on against the same world.
    fn woken(source: &str, timer: &TimerPark, world: &mut World, parks: &mut Parks) -> Outcome {
        block_on(resume(&mut Hosts::new().adapters(world).store(parks), &input(source), &timer.state, Wake::Timer)).unwrap()
    }

    /// The handler holds a closure written in it and `why` across the park.
    const HANDLED: &str = "  write game-[:notes]-> { Title: \"held\" } else (why) {\n    tag = (s: <text>) => { return \"${s}!\" }\n    await sleep(1h)\n    write game-[:notes]-> { Title: tag(why.Kind) }\n  }\n  write game-[:notes]-> { Title: \"after\" }\n";

    #[test]
    fn a_run_paused_in_a_handler_resumes_there_and_does_not_resend() {
        let source = movement("", HANDLED);
        let (timer, mut world, mut parks) = parked(&source);
        assert_eq!(timer.address, "s0.b0.s1");
        assert_eq!(creates(&world, "held"), 1);
        let before = world.calls.len();
        let state = plain(&timer.state);
        // `why` is a record of a type the catalog describes, held as data:
        // like a declared node whose fields borrow a system's types, it is
        // saved with no type, and a resume that names it checks the whole text.
        assert_eq!(declared(&state, "why"), json!({ "at": [4, 49] }), "{state}");
        every_name_is_declared_as_the_checker_lists(&state, &source, &catalog());

        let done = woken(&source, &timer, &mut world, &mut parks);
        assert!(matches!(done, Outcome::Finished(_)), "{done:?}");
        let resumed = World { calls: world.calls[before..].to_vec(), ..World::default() };
        assert_eq!(naming(&resumed, "held"), 0, "no call for the refused write after the resume: {:?}", resumed.calls);
        assert_eq!(creates(&world, "held"), 1, "the refused write was sent once");
        assert_eq!(titles(&world), vec!["LegalHold!", "after"], "why.Kind and the closure survive the park; the run goes on after the write");
    }

    /// The members a saved state holds: a park in a handler adds none to a
    /// park in an `if` arm.
    #[test]
    fn a_park_in_a_handler_saves_what_a_park_in_an_if_arm_saves() {
        let keys = |state: &Json| -> Vec<String> { state.as_object().unwrap().keys().cloned().collect() };
        let handled = plain(&parked(&movement("", HANDLED)).0.state);
        let arm = movement("", "  if (monster.Name == \"Dragon\") {\n    tag = (s: <text>) => { return \"${s}!\" }\n    await sleep(1h)\n    write game-[:notes]-> { Title: tag(\"x\") }\n  }\n");
        clean(&arm);
        let (mut world, mut parks) = (World::default(), Parks::default());
        assert!(matches!(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&arm))).unwrap(), Outcome::Parked(_)));
        let in_arm = plain(&parks.timers.pop().unwrap().state);
        assert_eq!(keys(&handled), keys(&in_arm));
        assert_eq!(handled["version"], json!(4));
    }

    #[test]
    fn a_bound_write_resumed_in_a_handler_that_finishes_is_absent() {
        let body = "  n = write game-[:notes]-> { Title: \"held\" } else (why) {\n    await sleep(1h)\n  }\n  write game-[:notes]-> { Title: n?.Title ?? \"absent\" }\n";
        let source = movement("", body);
        let (timer, mut world, mut parks) = parked(&source);
        assert_eq!(timer.address, "s0.b0.s0");
        let done = woken(&source, &timer, &mut world, &mut parks);
        assert!(matches!(done, Outcome::Finished(_)), "{done:?}");
        assert_eq!(titles(&world), vec!["absent"]);
        assert_eq!(creates(&world, "held"), 1);
    }

    /// One member of three refused, its handler parking: the others are not
    /// run again, and the op finishes when the member does.
    #[test]
    fn a_handler_inside_map_resumes_in_its_member() {
        let body = "  map([\"a\", \"held\", \"c\"], (t) => {\n    write game-[:notes]-> { Title: t } else (why) {\n      await sleep(1h)\n      write game-[:notes]-> { Title: \"${t} ${why.Kind}\" }\n    }\n  })\n  write game-[:notes]-> { Title: \"after\" }\n";
        let source = movement("", body);
        let (timer, mut world, mut parks) = parked(&source);
        assert_eq!(timer.address, "s0.c0.i1.s0.b0.s0");
        assert_eq!(titles(&world), vec!["a"], "members run one at a time: the third waits for the second");
        let done = woken(&source, &timer, &mut world, &mut parks);
        assert!(matches!(done, Outcome::Finished(_)), "{done:?}");
        assert_eq!(titles(&world), vec!["a", "held LegalHold", "c", "after"]);
        assert_eq!((creates(&world, "a"), creates(&world, "held"), creates(&world, "c")), (1, 1, 1), "no member's write sent twice");
    }

    #[test]
    fn a_handler_that_pauses_twice_resumes_twice() {
        let body = "  write game-[:notes]-> { Title: \"held\" } else (why) {\n    k = why.Rule\n    await sleep(1h)\n    write game-[:notes]-> { Title: \"first ${k}\" }\n    await sleep(1h)\n    write game-[:notes]-> { Title: \"second ${why.Kind}\" }\n  }\n  write game-[:notes]-> { Title: \"after\" }\n";
        let source = movement("", body);
        let (first, mut world, mut parks) = parked(&source);
        assert_eq!(first.address, "s0.b0.s1");
        let again = woken(&source, &first, &mut world, &mut parks);
        assert!(matches!(again, Outcome::Parked(_)), "{again:?}");
        let second = parks.timers.pop().unwrap();
        assert_eq!(second.address, "s0.b0.s3");
        let done = woken(&source, &second, &mut world, &mut parks);
        assert!(matches!(done, Outcome::Finished(_)), "{done:?}");
        assert_eq!(titles(&world), vec!["first R-12", "second LegalHold", "after"]);
        assert_eq!(creates(&world, "held"), 1);
    }

    /// The text the run is read against no longer handles the refusal: no
    /// code is known to be behind the run, and the resume refuses the
    /// address rather than run the write again.
    #[test]
    fn a_run_parked_in_a_handler_whose_text_lost_the_handler_does_not_resume_there() {
        let source = movement("", HANDLED);
        let (timer, mut world, mut parks) = parked(&source);
        let parsed = |source: &str| crate::program::parse(source).unwrap().program;
        let still = |source: &str| crate::still_runs::still_runs(&parsed(source), &Default::default(), &crate::still_runs::Parked { function: Some("m"), state: &timer.state.0 });
        assert!(!still(&source).past.is_empty(), "the handler's first statement is behind the run");
        let lost = movement("", "  write game-[:notes]-> { Title: \"held\" }\n  write game-[:notes]-> { Title: \"after\" }\n");
        assert_eq!(still(&lost).past, vec![], "nothing is known to be behind the run");
        let before = world.calls.len();
        let refused = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &super::input(&lost), &timer.state, Wake::Timer)).unwrap();
        assert!(matches!(refused, Outcome::Failed(_)), "{refused:?}");
        assert_eq!(world.calls.len(), before, "nothing was sent: {:?}", &world.calls[before..]);
    }
}

/// A fold whose answer is its last carried value parks holding that value
/// alone: the members before it park as answered with nothing kept, which
/// a resumed fold reads past, as the 0.18.2 engine does too. Woken, it
/// reaches the answer it reaches without the park.
#[test]
fn a_fold_that_parks_keeps_only_its_last_carried_value_and_resumes_to_the_same_answer() {
    let fold = |sleeps: &str| {
        movement(
            "",
            &format!("  xs = [1, 2, 3, 4, 5]\n  built = reduce(xs, (acc, x) => {{\n{sleeps}    return List.compact(acc, x)\n  }}, [0])\n  total = reduce(built, (acc, x) => acc + x, 0)\n  write game-[:notes]-> {{ Title: \"${{count(built)}} ${{total}}\" }}\n"),
        )
    };
    let mut straight = World::default();
    finished(block_on(run(&mut Hosts::new().adapters(&mut straight), &input(&fold("")))));
    assert_eq!(titles(&straight), vec!["6 15"]);

    let parking = fold("    if (x == 2 || x == 4) {\n      await sleep(1h)\n    }\n");
    let (mut world, mut parks) = (World::default(), Parks::default());
    let mut outcome = block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&parking))).unwrap();
    let mut kept_at_each_park = Vec::new();
    while matches!(outcome, Outcome::Parked(_)) {
        // The fold's park: its members' rows written after its own state.
        let park = parks.exports.iter().rposition(|(_, export)| export.branch_index == -1).unwrap();
        let kept = parks.exports[park + 1..].iter().map(|(_, export)| export.exports.0.to_string().contains(r#"["kept",true]"#)).collect::<Vec<_>>();
        kept_at_each_park.push(kept);
        let timer = parks.timers.pop().unwrap();
        outcome = block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input(&parking), &timer.state, Wake::Timer)).unwrap();
    }
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    assert_eq!(titles(&world), vec!["6 15"]);
    // Parked at the second member: the first's list is kept. At the fourth:
    // the third's list is kept, the two before it answered with nothing kept.
    assert_eq!(kept_at_each_park, vec![vec![true], vec![false, false, true]]);
}
