//! The system unit (Henry 2026-12-20): the host's own events, `listen to
//! system-[e:Events WHERE e.Kind == "Run Failed"]-> fire report`, in every
//! file's scope with no import, as `cron` and `manual` are (crate::units).
//! Each host builds it natively and it is never published.
//!
//! What it declares is written once, in data/system_unit.json, which the Node
//! host is held to as well: its manifest text, its one entry point `Events`,
//! the `Event` record type with its fields, and the kinds an event is of.
//! listen-fire serves those parts as written.
//!
//! Its events are polled, as cron's ticks are, in process: `poll` reads the
//! host's facts through the records door's reads (crate::records_door::read),
//! so each fact about a run is kept in the write ledger as the door keeps it.
//! What a poll answers for given facts is pinned, for this version and the
//! Node one alike, by testdata/system_unit/poll_cases.json.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::json::{Js, Obj};
use crate::wire::{js_of_json, json_of_js};

pub const SYSTEM: &str = "system";

/// The unit's one edge.
pub const EVENTS: &str = "Events";

/// The type what lands on `Events` is.
pub const EVENT: &str = "Event";

const DESCRIPTION: &str = include_str!("../data/system_unit.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Description {
    manifest: Manifest,
    entry_point: serde_json::Value,
    event_type: serde_json::Value,
    kinds: Vec<Kind>,
}

/// One kind of event: the `Kind` an author writes, and the id its events' ids start with.
#[derive(Deserialize)]
struct Kind {
    name: String,
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    description: String,
    listen_settings_become: serde_json::Value,
}

/// Read once; the file is compiled in, so `the_unit_answers_the_description_file`
/// fails on a file this cannot read before any build ships it.
static READ: LazyLock<Description> = LazyLock::new(|| serde_json::from_str(DESCRIPTION).expect("data/system_unit.json is the system unit's description"));

/// The manifest's `description`: what the unit is, for the catalog.
pub fn description() -> String {
    READ.manifest.description.clone()
}

/// How a 0.12 settings listen on the unit is written as a traversal.
pub fn listen_vocabulary() -> Obj {
    let mut vocabulary = Obj::new();
    vocabulary.insert("listenSettingsBecome".into(), js_of_json(&READ.manifest.listen_settings_become));
    vocabulary
}

/// `listEntryPoints`: `Events`, polled.
pub fn entry_points() -> Vec<Js> {
    vec![js_of_json(&READ.entry_point)]
}

/// Every type the unit describes: `Event`.
pub fn descriptors() -> Vec<Js> {
    vec![js_of_json(&READ.event_type)]
}

// ── The poll ────────────────────────────────────────────────────────────────

/// A fact's time is stamped before its row commits, so a row can appear with
/// a time already behind the mark. Reading only rows older than this keeps
/// the mark behind every write still in flight.
pub const SETTLE_MS: i64 = 10_000;

/// Rows per kind per poll: more waits for the next poll.
pub const PAGE_SIZE: i64 = 100;

/// The lowest id, for a mark that has passed no row at its instant yet.
const NIL_ID: &str = "00000000-0000-0000-0000-000000000000";

const RUN_FAILED: &str = "Run Failed";
const RUN_PAUSED: &str = "Run Paused";
const RELEASE_APPLIED: &str = "Release Applied";
const WAIT_LOST_ITS_RECORD: &str = "Wait Lost Its Record";
const ARRIVAL_NOT_JUDGED: &str = "Arrival Not Judged";

/// The field a listen narrows the kinds by.
const KIND_FIELD: &str = "Kind";

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunMark {
    pub at: String,
    pub run_id: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitMark {
    pub at: String,
    pub wait_id: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ReleaseMark {
    pub at: String,
    pub version: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct UnjudgedMark {
    pub at: String,
    pub listen: String,
    pub arrival: String,
    /// Absent in a cursor kept before replays were attempts of their own: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<i64>,
}

/// Where the last poll stopped, per source of facts. A mark this host has no
/// facts for (a program notice, kept by another host) is carried as it came.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Cursor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed: Option<RunMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paused: Option<RunMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stranded: Option<WaitMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    releases: Option<ReleaseMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unjudged: Option<UnjudgedMark>,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

/// The program a fact is about.
#[derive(Clone, Deserialize)]
pub struct Automation {
    pub id: String,
    pub name: String,
}

/// A run that settled failed (or paused).
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettledRun {
    pub run_id: String,
    /// None for a run no program owns.
    pub automation: Option<Automation>,
    /// The listen whose arrival started it, by its pipeline.
    pub listen: Option<String>,
    /// A rehearsal (a dry run): its failure is not reported.
    pub rehearsal: bool,
    pub reason: String,
    pub at: String,
    /// Where a person opens it, when the host has such a page.
    #[serde(default)]
    pub url: Option<String>,
}

/// A wait parked on a record that was deleted (docs/contracts/stranded-waits.md).
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrandedWait {
    pub wait_id: String,
    pub run_id: String,
    pub automation: Option<Automation>,
    pub listen: Option<String>,
    pub adapter: String,
    pub edge: String,
    pub record_id: Option<String>,
    pub at: String,
}

#[derive(Clone, Deserialize)]
pub struct Release {
    pub version: String,
    pub at: String,
}

/// A listen that could not judge an arrival.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnjudgedArrival {
    pub listen: String,
    pub arrival: String,
    pub automation: Automation,
    pub delivery_id: Option<String>,
    pub edge: String,
    pub adapter: Option<String>,
    pub record_id: Option<String>,
    pub landing: Option<Value>,
    pub reason: String,
    /// The run whose write caused the arrival, when one did.
    pub cause: Option<String>,
    pub at: String,
    pub attempt: i64,
}

/// The host's facts, each read a page at a time after a mark, oldest first.
pub trait Records {
    /// Runs failed after `after` and no later than `until`.
    fn failed_runs(&self, after: &RunMark, until: &str, limit: i64) -> Result<Vec<SettledRun>, String>;
    /// Runs paused at their cost limit, likewise.
    fn paused_runs(&self, after: &RunMark, until: &str, limit: i64) -> Result<Vec<SettledRun>, String>;
    fn stranded_waits(&self, after: &WaitMark, limit: i64) -> Result<Vec<StrandedWait>, String>;
    fn releases(&self, after: &ReleaseMark, limit: i64) -> Result<Vec<Release>, String>;
    fn unjudged_arrivals(&self, after: &UnjudgedMark, limit: i64) -> Result<Vec<UnjudgedArrival>, String>;
    /// The web app's base URL an event's `Url` links into; None where the host has none.
    fn web_base_url(&self) -> Result<Option<String>, String>;
}

/// This host's facts, read through its records door in process.
pub struct DoorRecords;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DoorRun {
    run_id: String,
    file: String,
    movement: String,
    listen: Option<String>,
    rehearsal: bool,
    reason: String,
    at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DoorWait {
    wait_id: String,
    run_id: String,
    file: Option<String>,
    movement: Option<String>,
    listen: Option<String>,
    adapter_type: String,
    edge: String,
    record_id: Option<String>,
    at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DoorUnjudged {
    pipeline: String,
    arrival: String,
    file: String,
    movement: String,
    delivery_id: Option<String>,
    edge: String,
    #[serde(default)]
    adapter: Option<String>,
    record_id: Option<String>,
    #[serde(default)]
    landing: Option<Value>,
    reason: String,
    cause: Option<String>,
    at: String,
    #[serde(default)]
    attempt: i64,
}

fn automation_of(file: Option<String>, movement: Option<String>) -> Option<Automation> {
    Some(Automation { id: format!("{}:{}", file?, movement.as_deref()?), name: movement? })
}

impl DoorRecords {
    fn read<T: for<'de> Deserialize<'de>>(&self, method: &str, params: Value) -> Result<Vec<T>, String> {
        let answer = crate::records_door::read(method, &js_of_json(&params)).map_err(|e| format!("{SYSTEM}: reading {method}: {}", e.message()))?;
        serde_json::from_value(json_of_js(&answer)).map_err(|e| format!("{SYSTEM}: the records door answered {method} with what is not its rows: {e}"))
    }

    fn settled(&self, method: &str, after: &RunMark, until: &str, limit: i64) -> Result<Vec<SettledRun>, String> {
        let rows: Vec<DoorRun> = self.read(method, json!({ "after": after, "until": until, "limit": limit }))?;
        Ok(rows
            .into_iter()
            .map(|run| SettledRun {
                automation: automation_of(Some(run.file), Some(run.movement)),
                run_id: run.run_id,
                listen: run.listen,
                rehearsal: run.rehearsal,
                reason: run.reason,
                at: run.at,
                url: None,
            })
            .collect())
    }
}

impl Records for DoorRecords {
    fn failed_runs(&self, after: &RunMark, until: &str, limit: i64) -> Result<Vec<SettledRun>, String> {
        self.settled("records.failedRuns", after, until, limit)
    }

    fn paused_runs(&self, after: &RunMark, until: &str, limit: i64) -> Result<Vec<SettledRun>, String> {
        self.settled("records.pausedRuns", after, until, limit)
    }

    fn stranded_waits(&self, after: &WaitMark, limit: i64) -> Result<Vec<StrandedWait>, String> {
        let rows: Vec<DoorWait> = self.read("records.strandedWaits", json!({ "after": after, "limit": limit }))?;
        Ok(rows
            .into_iter()
            .map(|wait| StrandedWait {
                automation: automation_of(wait.file, wait.movement),
                wait_id: wait.wait_id,
                run_id: wait.run_id,
                listen: wait.listen,
                adapter: wait.adapter_type,
                edge: wait.edge,
                record_id: wait.record_id,
                at: wait.at,
            })
            .collect())
    }

    fn releases(&self, after: &ReleaseMark, limit: i64) -> Result<Vec<Release>, String> {
        self.read("records.releases", json!({ "after": after, "limit": limit }))
    }

    fn unjudged_arrivals(&self, after: &UnjudgedMark, limit: i64) -> Result<Vec<UnjudgedArrival>, String> {
        let after = json!({ "at": after.at, "pipeline": after.listen, "arrival": after.arrival, "attempt": after.attempt.unwrap_or(0) });
        let rows: Vec<DoorUnjudged> = self.read("records.unjudgedArrivals", json!({ "after": after, "limit": limit }))?;
        Ok(rows
            .into_iter()
            .map(|row| UnjudgedArrival {
                listen: row.pipeline,
                arrival: row.arrival,
                automation: Automation { id: format!("{}:{}", row.file, row.movement), name: row.movement },
                delivery_id: row.delivery_id,
                edge: row.edge,
                adapter: row.adapter,
                record_id: row.record_id,
                landing: row.landing,
                reason: row.reason,
                cause: row.cause,
                at: row.at,
                attempt: row.attempt,
            })
            .collect())
    }

    fn web_base_url(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// What a poll of `Events` asks: the listen's filter and the cursor the last
/// poll left, as the host keeps them, at `now_ms`.
pub struct PollAsked<'a> {
    pub filter: Option<&'a Value>,
    pub cursor: Option<&'a Js>,
    pub now_ms: i64,
}

/// What a poll of `Events` answered (`{ arrivals, cursor }`), and a line for
/// each fact it passed over that an operator is told of.
pub struct Polled {
    pub answer: Js,
    pub passed_over: Vec<String>,
}

/// The kinds a filter names (`Kind == "…"`, `Kind IN [...]`), by name; None
/// for none, or for one the unit cannot read (every kind is read, and the
/// host judges the filter).
fn kinds_taken(filter: Option<&Value>) -> Option<Vec<&'static str>> {
    let filter = filter?.as_object()?;
    let left = filter.get("left")?;
    let right = filter.get("right")?;
    if filter.get("type")?.as_str()? != "compare" || left.get("type")?.as_str()? != "property" || left.get("propertyTypeId")?.as_str()? != KIND_FIELD {
        return None;
    }
    let value = right.get("type").filter(|t| t.as_str() == Some("static")).and(right.get("value"))?;
    let names: Vec<&str> = match (filter.get("op")?.as_str()?, value) {
        ("eq", Value::String(name)) => vec![name.as_str()],
        ("in", Value::Array(names)) => names.iter().map(Value::as_str).collect::<Option<_>>()?,
        _ => return None,
    };
    Some(READ.kinds.iter().filter(|kind| names.contains(&kind.name.as_str())).map(|kind| kind_name(&kind.name)).collect())
}

/// A kind's name as the 'static the unit compares by.
fn kind_name(name: &str) -> &'static str {
    READ.kinds.iter().find(|kind| kind.name == name).map_or("", |kind| kind.name.as_str())
}

fn kind_id(name: &str) -> &'static str {
    READ.kinds.iter().find(|kind| kind.name == name).map_or("", |kind| kind.id.as_str())
}

/// One event: its fields, every one present, and what the host is told of it.
struct Event<'a> {
    kind: &'a str,
    id: String,
    at: &'a str,
    fields: Map<String, Value>,
    run: Option<&'a str>,
    listen: Option<&'a str>,
    taken: bool,
}

fn arrival(event: Event<'_>) -> Value {
    let mut fields = json!({
        "Automation": "", "Automation Id": "", "Run Id": "", "Version": "", "Reason": "", "Url": "",
        "Adapter": "", "Edge": "", "Record Id": "", "Listen": "", "Delivery Id": "", "Arrival Id": "", "Attempt": 0,
    });
    let held = fields.as_object_mut().expect("an object");
    held.extend(event.fields);
    held.insert("Event Id".into(), Value::String(event.id.clone()));
    held.insert(KIND_FIELD.into(), Value::String(event.kind.into()));
    held.insert("At".into(), Value::String(event.at.into()));
    let mut arrival = json!({
        "edge": EVENTS,
        "identity": event.id,
        "landing": { "recordId": event.id, "recordType": EVENT, "fields": fields },
        "occurredAt": event.at,
    });
    let out = arrival.as_object_mut().expect("an object");
    if let Some(run) = event.run {
        out.insert("about".into(), json!({ "recordType": "Run", "externalId": run }));
    }
    if let Some(listen) = event.listen {
        out.insert("notFor".into(), Value::String(listen.into()));
    }
    if event.taken {
        out.insert("takenApplied".into(), Value::Bool(true));
    }
    arrival
}

fn fields(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs.iter().map(|(name, value)| ((*name).to_string(), value.clone())).collect()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

/// `encodeURIComponent`: every byte but the unreserved marks, percent-encoded.
fn uri_component(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn run_event(kind: &'static str, run: &SettledRun, web_base_url: Option<&str>, taken: bool) -> Value {
    let activity = if kind == RUN_FAILED { "view=activity&status=failed" } else { "view=activity" };
    let url = match (&run.url, web_base_url, &run.automation) {
        (Some(url), _, _) => url.clone(),
        (None, Some(base), Some(automation)) => format!("{}/movements/{}?{activity}", base.strip_suffix('/').unwrap_or(base), uri_component(&automation.id)),
        _ => String::new(),
    };
    let (name, id) = run.automation.as_ref().map_or(("", ""), |a| (a.name.as_str(), a.id.as_str()));
    arrival(Event {
        kind,
        id: format!("{}:{}:{}", kind_id(kind), run.run_id, run.at),
        at: &run.at,
        fields: fields(&[("Automation", text(name)), ("Automation Id", text(id)), ("Run Id", text(&run.run_id)), ("Reason", text(&run.reason)), ("Url", Value::String(url))]),
        run: Some(&run.run_id),
        listen: run.listen.as_deref(),
        taken,
    })
}

fn wait_event(wait: &StrandedWait, taken: bool) -> Value {
    let (name, id) = wait.automation.as_ref().map_or(("", ""), |a| (a.name.as_str(), a.id.as_str()));
    arrival(Event {
        kind: WAIT_LOST_ITS_RECORD,
        id: format!("{}:{}:{}", kind_id(WAIT_LOST_ITS_RECORD), wait.wait_id, wait.at),
        at: &wait.at,
        fields: fields(&[
            ("Automation", text(name)),
            ("Automation Id", text(id)),
            ("Run Id", text(&wait.run_id)),
            ("Reason", Value::String(format!("the record it waits on was deleted: nothing will arrive on {}", wait.edge))),
            ("Adapter", text(&wait.adapter)),
            ("Edge", text(&wait.edge)),
            ("Record Id", text(wait.record_id.as_deref().unwrap_or_default())),
        ]),
        run: Some(&wait.run_id),
        listen: wait.listen.as_deref(),
        taken,
    })
}

fn unjudged_event(unjudged: &UnjudgedArrival, taken: bool) -> Value {
    arrival(Event {
        kind: ARRIVAL_NOT_JUDGED,
        // One per listen, arrival and attempt, however often it is found:
        // each replay that still cannot judge it is reported again.
        id: format!("{}:{}:{}:{}", kind_id(ARRIVAL_NOT_JUDGED), unjudged.listen, unjudged.arrival, unjudged.attempt),
        at: &unjudged.at,
        fields: fields(&[
            ("Automation", text(&unjudged.automation.name)),
            ("Automation Id", text(&unjudged.automation.id)),
            ("Reason", text(&unjudged.reason)),
            ("Edge", text(&unjudged.edge)),
            ("Record Id", text(unjudged.record_id.as_deref().unwrap_or_default())),
            ("Listen", text(&unjudged.listen)),
            ("Delivery Id", text(unjudged.delivery_id.as_deref().unwrap_or_default())),
            ("Arrival Id", text(&unjudged.arrival)),
            ("Attempt", Value::from(unjudged.attempt)),
        ]),
        run: unjudged.cause.as_deref(),
        listen: Some(&unjudged.listen),
        taken,
    })
}

/// Whether the arrival a listen could not judge is itself one of this unit's
/// `Arrival Not Judged` events. It is never reported in turn: two listens on
/// `Events` that cannot judge such events would report each other's without
/// end, once a poll, and no run would ever start for the loop breaker to count.
fn is_unjudged_report(unjudged: &UnjudgedArrival) -> bool {
    unjudged.adapter.as_deref() == Some(SYSTEM)
        && unjudged.edge == EVENTS
        && unjudged.landing.as_ref().and_then(|l| l.get("fields")).and_then(|f| f.get(KIND_FIELD)).and_then(Value::as_str) == Some(ARRIVAL_NOT_JUDGED)
}

/// The rows no later than `until`: a row inside the settle window waits for
/// the next poll, and so does every one after it.
fn settled<T>(mut rows: Vec<T>, at: impl Fn(&T) -> &str, until_ms: i64) -> Vec<T> {
    let past = rows.iter().position(|row| crate::units::ms_of(at(row)).is_some_and(|ms| ms > until_ms)).unwrap_or(rows.len());
    rows.truncate(past);
    rows
}

/// One poll of `Events` over the host's facts. The first poll (no cursor)
/// sets the marks and emits nothing: going live never replays what happened
/// before anyone listened. Each later one emits each new fact of the kinds
/// the listen asked for once, oldest first per kind, and sets the mark of a
/// kind the cursor has none for, emitting nothing of it.
///
/// A program is never told about its own listen's failures: each event about
/// a run is `notFor` the listen that started that run, and `about` the run,
/// so a handler failing on another listen's failures is a chain the loop
/// breaker caps.
pub fn poll(records: &dyn Records, asked: &PollAsked<'_>) -> Result<Polled, String> {
    let taken = kinds_taken(asked.filter);
    let wants = |kind: &str| taken.as_ref().is_none_or(|kinds| kinds.contains(&kind));
    let taken_applied = taken.is_some();
    let previous: Option<Cursor> = match asked.cursor.map(json_of_js) {
        Some(cursor @ Value::Object(_)) => Some(serde_json::from_value(cursor).map_err(|e| format!("{SYSTEM}: the cursor of {EVENTS} is not one it keeps: {e}"))?),
        _ => None,
    };
    let until_ms = asked.now_ms - SETTLE_MS;
    let until = crate::store::iso_at(until_ms);
    let run_mark = || RunMark { at: until.clone(), run_id: NIL_ID.into() };

    // A source arms where it is first asked for, whenever that is: the first
    // poll arms each of them, and a later one arms one a cursor lacks.
    let mut next = previous.clone().unwrap_or_default();
    if wants(RUN_FAILED) {
        next.failed.get_or_insert_with(run_mark);
    }
    if wants(RUN_PAUSED) {
        next.paused.get_or_insert_with(run_mark);
    }
    if wants(WAIT_LOST_ITS_RECORD) {
        next.stranded.get_or_insert_with(|| WaitMark { at: until.clone(), wait_id: NIL_ID.into() });
    }
    if wants(RELEASE_APPLIED) {
        next.releases.get_or_insert_with(|| ReleaseMark { at: until.clone(), version: String::new() });
    }
    if wants(ARRIVAL_NOT_JUDGED) {
        next.unjudged.get_or_insert_with(|| UnjudgedMark { at: until.clone(), listen: String::new(), arrival: String::new(), attempt: Some(0) });
    }
    let answer = |arrivals: Vec<Value>, next: &Cursor| -> Result<Js, String> {
        let cursor = serde_json::to_value(next).map_err(|e| e.to_string())?;
        Ok(js_of_json(&json!({ "arrivals": arrivals, "cursor": cursor })))
    };
    let Some(previous) = previous else {
        return Ok(Polled { answer: answer(Vec::new(), &next)?, passed_over: Vec::new() });
    };

    let mut arrivals = Vec::new();
    let mut passed_over = Vec::new();
    let web_base_url = if wants(RUN_FAILED) || wants(RUN_PAUSED) { records.web_base_url()? } else { None };
    let settled_runs: [(&'static str, Option<&RunMark>, &mut Option<RunMark>); 2] = [(RUN_FAILED, previous.failed.as_ref(), &mut next.failed), (RUN_PAUSED, previous.paused.as_ref(), &mut next.paused)];
    for (kind, mark, next) in settled_runs {
        let Some(mark) = mark.filter(|_| wants(kind)) else { continue };
        let runs = if kind == RUN_FAILED { records.failed_runs(mark, &until, PAGE_SIZE)? } else { records.paused_runs(mark, &until, PAGE_SIZE)? };
        if let Some(last) = runs.last() {
            *next = Some(RunMark { at: last.at.clone(), run_id: last.run_id.clone() });
        }
        // A run no program owns, or a rehearsal: the mark passes it, nothing is said.
        arrivals.extend(runs.iter().filter(|run| run.automation.is_some() && !run.rehearsal).map(|run| run_event(kind, run, web_base_url.as_deref(), taken_applied)));
    }
    if let Some(mark) = previous.stranded.as_ref().filter(|_| wants(WAIT_LOST_ITS_RECORD)) {
        let waits = settled(records.stranded_waits(mark, PAGE_SIZE)?, |w| &w.at, until_ms);
        if let Some(last) = waits.last() {
            next.stranded = Some(WaitMark { at: last.at.clone(), wait_id: last.wait_id.clone() });
        }
        arrivals.extend(waits.iter().map(|wait| wait_event(wait, taken_applied)));
    }
    if let Some(mark) = previous.releases.as_ref().filter(|_| wants(RELEASE_APPLIED)) {
        let releases = settled(records.releases(mark, PAGE_SIZE)?, |r| &r.at, until_ms);
        if let Some(last) = releases.last() {
            next.releases = Some(ReleaseMark { at: last.at.clone(), version: last.version.clone() });
        }
        for release in &releases {
            arrivals.push(arrival(Event {
                kind: RELEASE_APPLIED,
                id: format!("{}:{}", kind_id(RELEASE_APPLIED), release.version),
                at: &release.at,
                fields: fields(&[("Version", text(&release.version)), ("Reason", Value::String(format!("release {} is running", release.version)))]),
                run: None,
                listen: None,
                taken: taken_applied,
            }));
        }
    }
    if let Some(mark) = previous.unjudged.as_ref().filter(|_| wants(ARRIVAL_NOT_JUDGED)) {
        let unjudged = settled(records.unjudged_arrivals(mark, PAGE_SIZE)?, |u| &u.at, until_ms);
        if let Some(last) = unjudged.last() {
            next.unjudged = Some(UnjudgedMark { at: last.at.clone(), listen: last.listen.clone(), arrival: last.arrival.clone(), attempt: Some(last.attempt) });
        }
        for one in &unjudged {
            if is_unjudged_report(one) {
                passed_over.push(format!(
                    "{SYSTEM}: {} could not judge the {ARRIVAL_NOT_JUDGED} event {} ({}); not reported, so no listen is told of another's report about it",
                    one.automation.id,
                    one.record_id.as_deref().unwrap_or_default(),
                    one.reason
                ));
                continue;
            }
            arrivals.push(unjudged_event(one, taken_applied));
        }
    }
    Ok(Polled { answer: answer(arrivals, &next)?, passed_over })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> serde_json::Value {
        serde_json::from_str(DESCRIPTION).unwrap()
    }

    fn json_of(js: &Js) -> serde_json::Value {
        serde_json::from_str(&js.to_json()).unwrap()
    }

    #[test]
    fn the_unit_answers_the_description_file() {
        let file = file();
        assert_eq!(entry_points().iter().map(json_of).collect::<Vec<_>>(), [file["entryPoint"].clone()]);
        assert_eq!(descriptors().iter().map(json_of).collect::<Vec<_>>(), [file["eventType"].clone()]);
        assert_eq!(description(), file["manifest"]["description"].as_str().unwrap());
        assert_eq!(json_of(&Js::Obj(listen_vocabulary())), serde_json::json!({ "listenSettingsBecome": file["manifest"]["listenSettingsBecome"] }));
        crate::externals::settings_become(&listen_vocabulary()["listenSettingsBecome"]).expect("the listen vocabulary is one listen-fire reads");

        let entry = &entry_points()[0];
        assert_eq!((entry.get("collectionName").and_then(Js::as_str), entry.get("typeId").and_then(Js::as_str)), (Some(EVENTS), Some(EVENT)));
        assert!(Js::is_true(entry.get("listenable")) && Js::is_false(entry.get("readable")) && Js::is_false(entry.get("writable")));

        // The 16 fields, each with its kind, read only and always there.
        let event = &descriptors()[0];
        let fields: Vec<(&str, &str)> = event.get("fields").and_then(Js::as_array).unwrap().iter().map(|f| (f.get("fieldId").and_then(Js::as_str).unwrap(), f.get("kind").and_then(Js::as_str).unwrap())).collect();
        let string = |name| (name, "string");
        assert_eq!(
            fields,
            [
                string("Event Id"),
                ("Kind", "enum"),
                string("Automation"),
                string("Automation Id"),
                string("Run Id"),
                string("Version"),
                string("Reason"),
                string("Url"),
                ("At", "date"),
                string("Adapter"),
                string("Edge"),
                string("Record Id"),
                string("Listen"),
                string("Delivery Id"),
                string("Arrival Id"),
                ("Attempt", "number"),
            ]
        );
        for field in event.get("fields").and_then(Js::as_array).unwrap() {
            assert!(Js::is_true(field.get("required")) && Js::is_false(field.get("writable")), "{}", field.to_json());
        }

        // The 7 kinds, in the file's order, are what `Kind` may be.
        let kinds: Vec<&str> = file["kinds"].as_array().unwrap().iter().map(|k| k["name"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["Run Failed", "Run Paused", "Validation Issue", "Deprecated Version", "Release Applied", "Wait Lost Its Record", "Arrival Not Judged"]);
        let kind = event.get("fields").and_then(Js::as_array).unwrap().iter().find(|f| f.get("fieldId").and_then(Js::as_str) == Some("Kind")).unwrap();
        assert_eq!(kind.get("enumValues").and_then(Js::as_array).unwrap().iter().filter_map(Js::as_str).collect::<Vec<_>>(), kinds);
    }

    // ── The poll ────────────────────────────────────────────────────────────

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Cases {
        settle_seconds: i64,
        page_size: i64,
        cases: Vec<Case>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Case {
        name: String,
        records: Facts,
        #[serde(default)]
        web_base_url: Option<String>,
        cursor: Value,
        filter: Value,
        now: String,
        expect: Value,
    }

    #[derive(Deserialize)]
    struct Facts {
        #[serde(default)]
        failed: Vec<SettledRun>,
        #[serde(default)]
        stranded: Vec<StrandedWait>,
        #[serde(default)]
        releases: Vec<Release>,
        #[serde(default)]
        unjudged: Vec<UnjudgedArrival>,
    }

    /// A host's facts as a store reads them: each list oldest first, after
    /// the mark by (time, id), the first `limit`; failed runs also no later
    /// than `until` (as the Node module's test reads the same file).
    struct Held<'a> {
        facts: &'a Facts,
        web_base_url: Option<String>,
    }

    fn after<'r, T>(rows: &'r [T], at: &str, mark: &str, key: impl Fn(&T) -> (String, String)) -> impl Iterator<Item = &'r T> {
        let (at, mark) = (at.to_string(), mark.to_string());
        rows.iter().filter(move |row| {
            let (row_at, id) = key(row);
            row_at > at || (row_at == at && id > mark)
        })
    }

    fn page<'r, T: Clone + 'r>(rows: impl Iterator<Item = &'r T>, limit: i64) -> Vec<T> {
        rows.take(usize::try_from(limit).unwrap()).cloned().collect()
    }

    impl Records for Held<'_> {
        fn failed_runs(&self, mark: &RunMark, until: &str, limit: i64) -> Result<Vec<SettledRun>, String> {
            Ok(page(after(&self.facts.failed, &mark.at, &mark.run_id, |r| (r.at.clone(), r.run_id.clone())).filter(|r| r.at.as_str() <= until), limit))
        }
        fn paused_runs(&self, _: &RunMark, _: &str, _: i64) -> Result<Vec<SettledRun>, String> {
            Ok(Vec::new())
        }
        fn stranded_waits(&self, mark: &WaitMark, limit: i64) -> Result<Vec<StrandedWait>, String> {
            Ok(page(after(&self.facts.stranded, &mark.at, &mark.wait_id, |w| (w.at.clone(), w.wait_id.clone())), limit))
        }
        fn releases(&self, mark: &ReleaseMark, limit: i64) -> Result<Vec<Release>, String> {
            Ok(page(after(&self.facts.releases, &mark.at, &mark.version, |r| (r.at.clone(), r.version.clone())), limit))
        }
        fn unjudged_arrivals(&self, mark: &UnjudgedMark, limit: i64) -> Result<Vec<UnjudgedArrival>, String> {
            let marked = format!("{} {} {}", mark.listen, mark.arrival, mark.attempt.unwrap_or(0));
            Ok(page(after(&self.facts.unjudged, &mark.at, &marked, |u| (u.at.clone(), format!("{} {} {}", u.listen, u.arrival, u.attempt))), limit))
        }
        fn web_base_url(&self) -> Result<Option<String>, String> {
            Ok(self.web_base_url.clone())
        }
    }

    #[test]
    fn each_poll_case_is_answered_as_shared() {
        let read: Cases = serde_json::from_str(include_str!("../testdata/system_unit/poll_cases.json")).unwrap();
        assert_eq!((read.settle_seconds * 1000, read.page_size), (SETTLE_MS, PAGE_SIZE), "the cases run with the unit's settle lag and page size");
        let mut answered = Map::new();
        let mut expected = Map::new();
        for case in &read.cases {
            let host = Held { facts: &case.records, web_base_url: case.web_base_url.clone() };
            let cursor = (!case.cursor.is_null()).then(|| js_of_json(&case.cursor));
            let asked = PollAsked { filter: Some(&case.filter).filter(|f| !f.is_null()), cursor: cursor.as_ref(), now_ms: crate::units::ms_of(&case.now).unwrap() };
            let polled = poll(&host, &asked).unwrap_or_else(|e| panic!("{}: {e}", case.name));
            answered.insert(case.name.clone(), json_of_js(&polled.answer));
            expected.insert(case.name.clone(), case.expect.clone());
        }
        // Case by case, so a failure says which.
        for (name, expect) in &expected {
            assert_eq!(&answered[name], expect, "{name}");
        }
    }

    /// The door over `store`, its facts kept in the ledger for 80 seconds.
    fn door_over(store: &std::rc::Rc<dyn crate::backend::RunHostStore>) {
        crate::records_door::install(store.clone(), 80_000);
    }

    fn a_reported_failure_is_kept_in_the_ledger_once(store: std::rc::Rc<dyn crate::backend::RunHostStore>, rows_of: impl Fn(&str) -> i64) {
        use crate::store::{RunStart, iso_at};
        door_over(&store);
        let now = crate::limiter::now_ms();
        let armed = poll(&DoorRecords, &PollAsked { filter: None, cursor: None, now_ms: now }).unwrap();
        let cursor = armed.answer.get("cursor").cloned().unwrap();

        let id = uuid::Uuid::new_v4().to_string();
        let input = r#"{"event":{"pipelineInputId":"listen:ops:report:0a1b2c3d"},"chain":["run-0"]}"#;
        store.start_run(&RunStart { id: &id, file: "ops", movement: "breaks", started_at: &iso_at(now + 1_000), input, delivery_id: None, team_id: None, fired_by: None }).unwrap();
        store.settle_run(&id, "failed", &Js::Obj(crate::obj! { "error" => Js::str("boom") }), &iso_at(now + 2_000)).unwrap();

        // Read twice from one cursor, as a poll retried after its answer was lost is.
        let later = PollAsked { filter: None, cursor: Some(&cursor), now_ms: now + 2_000 + SETTLE_MS };
        for _ in 0..2 {
            let polled = poll(&DoorRecords, &later).unwrap();
            let arrivals = polled.answer.get("arrivals").and_then(Js::as_array).unwrap();
            let failed: Vec<&Js> = arrivals.iter().filter(|a| a.get("about").and_then(|about| about.get("externalId")).and_then(Js::as_str) == Some(&id)).collect();
            assert_eq!(failed.len(), 1, "{}", polled.answer.to_json());
            let fields = failed[0].get("landing").and_then(|l| l.get("fields")).unwrap();
            assert_eq!(fields.get("Kind").and_then(Js::as_str), Some(RUN_FAILED));
            assert_eq!(fields.get("Automation").and_then(Js::as_str), Some("breaks"));
            assert_eq!(fields.get("Automation Id").and_then(Js::as_str), Some("ops:breaks"));
            assert_eq!(fields.get("Reason").and_then(Js::as_str), Some("boom"));
            assert_eq!(failed[0].get("notFor").and_then(Js::as_str), Some("listen:ops:report:0a1b2c3d"));
        }
        let about = crate::loop_breaker::LedgerRecord { adapter: crate::loop_breaker::HOST, record_type: crate::loop_breaker::HOST_RUN, external_id: &id };
        let deepest = store.deepest_write(&about, &crate::store::iso(-60_000)).unwrap().unwrap();
        assert_eq!((deepest.run_id.as_str(), deepest.depth), (id.as_str(), 1), "the failure is the run's own write, at its place in its chain");
        assert_eq!(rows_of(&id), 1, "one row in the ledger however often the fact is read");
    }

    #[test]
    fn a_reported_failure_is_kept_in_the_ledger_once_in_the_state_file() {
        let dir = std::env::temp_dir().join(format!("lf-system-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = std::rc::Rc::new(crate::store::Store::open(&dir.join("state.db")).unwrap());
        let counted = store.clone();
        a_reported_failure_is_kept_in_the_ledger_once(store, |id| counted.db.query_row("select count(*) from write_ledger where run_id = ?", rusqlite::params![id], |r| r.get(0)).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Over Postgres when LF_TEST_PG names a database to set up and write into.
    #[cfg(feature = "postgres")]
    #[test]
    fn a_reported_failure_is_kept_in_the_ledger_once_over_postgres() {
        let Some(url) = std::env::var("LF_TEST_PG").ok().filter(|u| !u.is_empty()) else { return };
        crate::pg_store::PgStore::migrate(&url).unwrap();
        let store = std::rc::Rc::new(crate::pg_store::PgStore::connect(&url, crate::backend::POSTGRES_TENANT).unwrap());
        let counted = store.clone();
        a_reported_failure_is_kept_in_the_ledger_once(store, |id| counted.ledger_rows_of(id).unwrap());
    }
}
