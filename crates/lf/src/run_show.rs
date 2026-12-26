//! `listen-fire runs show <run-id>` as text: what an agent reads to fix a run,
//! each fact once. Its status and error; the event, as the records that
//! arrived (the landing and each carried parent), each with its record type's
//! first sentence (what its values are, as the catalog says it: Stripe's
//! amounts in major units) and the fields its record type declares; one line
//! per write and per trace entry; what it is parked on; its earlier attempts.
//! `--json` is the whole document (crate::lfjson).
//!
//! A module puts its raw fields on an arrival beside the typed ones
//! (adapter protocol, Reporting arrivals), and only its schema tells them
//! apart. So the event's own module, and no other, is started and described;
//! when it cannot be, the text says why and shows every field.

use std::collections::BTreeMap;
use std::io::Write;

use movement_engine::stamp::{Stamped, stamped};
use movement_parser::catalog::types::{InstanceSchema, read_catalog};

use crate::catalog::{connections_of, unit_schema};
use crate::check::describe_as;
use crate::externals::{scan_externals, start_externals};
use crate::json::{Js, Obj};
use crate::project::Project;
use crate::secrets::Secrets;

/// A value longer than this, as JSON, is cut in the text.
const VALUE_CHARS: usize = 300;

/// A record type as its module declares it.
#[derive(Default)]
struct Declared {
    /// Its description's first sentence, as the catalog text shows it.
    about: Option<String>,
    /// Each field, with the key its module puts it under on an arrival (its
    /// field id, where that is not its name).
    fields: Vec<(String, String)>,
}

/// The record types the event's records are, by name; or why they could not be read.
type Typing = Result<BTreeMap<String, Declared>, String>;

pub async fn command(project: &Project, doc: &Js, tenant: &str, out: &mut impl Write) -> Result<i32, String> {
    let run = doc.get("run").cloned().unwrap_or(Js::Null);
    let typing = match run.get("event").and_then(|e| e.get("arrival")) {
        Some(arrival) => declared_fields(project, arrival, tenant).await,
        None => Ok(BTreeMap::new()),
    };
    writeln!(out, "{}", text(&run, &typing)).map_err(|e| e.to_string())?;
    Ok(0)
}

/// The fields each record type on the arrival declares, read from its module.
async fn declared_fields(project: &Project, arrival: &Js, tenant: &str) -> Typing {
    let adapter = arrival.get("adapterType").and_then(Js::as_str).ok_or("the arrival names no module")?;
    let records = records_of(arrival);
    let wanted: Vec<&str> = records.iter().filter_map(|(record, _)| record.get("recordType").and_then(Js::as_str)).collect();
    let externals = scan_externals(project)?;
    if let Some(unit) = crate::units::unit_named(adapter, externals.iter().map(|e| e.manifest.name.as_str())) {
        return declared_in(&unit_schema(unit), &wanted);
    }
    let external = externals.into_iter().find(|e| e.manifest.name == adapter).ok_or_else(|| format!("no module \"{adapter}\" is installed here"))?;
    let secrets = Secrets::open(project, &crate::connect::process_env())?;
    let credentials = secrets.credentials();
    let running = start_externals(project, std::slice::from_ref(&external), credentials, tenant).await?;
    let running = running.first().ok_or_else(|| format!("module \"{adapter}\" did not answer its manifest"))?;
    let connections = connections_of(running, credentials);
    // Every connection the module can make, credential-free first: one
    // connection's types may not be another's (two workspaces).
    let tries = (!connections.credential_required).then_some(None).into_iter().chain(connections.credentials.iter().map(|c| Some(*c)));
    let mut found = BTreeMap::new();
    let mut refused = None;
    for credential in tries {
        match describe_as(running, &crate::check::Describing { credentials, state: crate::credential_calls::StateOf::none(), tenant }, credential, None).await {
            Ok((_, schema)) => match declared_in(&schema, &wanted) {
                Ok(declared) => {
                    for (name, declared) in declared {
                        found.entry(name).or_insert(declared);
                    }
                }
                Err(why) => refused = Some(why),
            },
            Err(why) => refused = Some(why),
        }
        if wanted.iter().all(|w| found.contains_key(*w)) {
            break;
        }
    }
    match refused {
        Some(why) if found.is_empty() => Err(why.lines().next().unwrap_or_default().to_string()),
        _ => Ok(found),
    }
}

/// What the schema's types declare for each stamp in `wanted`, a stamp read
/// as the engine reads one (its type's key, else the one type that shows it).
/// Err, the one message, when two types show a stamp: which fields a record
/// declares then depends on which type it is.
fn declared_in(schema: &Js, wanted: &[&str]) -> Result<BTreeMap<String, Declared>, String> {
    let schema: InstanceSchema = read_catalog(&schema.to_json())?;
    let mut declared = BTreeMap::new();
    for stamp in wanted {
        let key = match stamped(&schema, stamp) {
            Stamped::Key(key) => key,
            Stamped::NoType => continue,
            Stamped::Ambiguous(ambiguous) => return Err(ambiguous.message()),
        };
        let Some(position) = schema.positions.get(key) else { continue };
        let ids = position.field_ids.as_ref();
        let fields = position.properties.0.keys().map(|field| (field.clone(), ids.and_then(|ids| ids.get(field)).unwrap_or(field).clone())).collect();
        let about = position.description.as_deref().map(crate::modules::first_sentence);
        declared.insert(stamp.to_string(), Declared { about, fields });
    }
    Ok(declared)
}

/// The landing and each parent it carries, with how the text introduces each.
fn records_of(arrival: &Js) -> Vec<(Js, &'static str)> {
    let landing = arrival.get("landing").cloned().into_iter().map(|l| (l, "landed"));
    let parents = arrival.get("parents").and_then(Js::as_array).unwrap_or_default().iter().filter(|p| !matches!(p, Js::Null)).cloned().map(|p| (p, "carried"));
    landing.chain(parents).collect()
}

// ── The text ────────────────────────────────────────────────────────────────

fn text(run: &Js, typing: &Typing) -> String {
    let field = |key: &str| run.get(key).filter(|v| !matches!(v, Js::Null));
    let word = |key: &str| field(key).map(plain).unwrap_or_default();
    let mut out = Vec::new();
    let mut cut = false;

    let attempt = match field("attempt").and_then(|a| match a {
        Js::Num(n) => n.as_u64(),
        _ => None,
    }) {
        Some(n) if n > 1 => format!(" (attempt {n})"),
        _ => String::new(),
    };
    out.push(format!("run {}: {}:{} {}{attempt}", word("runId"), word("file"), word("movement"), word("status")));
    let mut when = vec![format!("started {}", word("startedAt"))];
    if let Some(finished) = field("finishedAt") {
        when.push(format!("finished {}", plain(finished)));
    }
    if let Some(delivery) = field("deliveryId") {
        when.push(format!("delivery {}", plain(delivery)));
    }
    if let Some(version) = field("languageVersion") {
        when.push(format!("language {}", plain(version)));
    }
    // What the run draws at random from: with it, `listen-fire run --seed` repeats the run.
    if let Some(seed) = field("seed") {
        when.push(format!("seed {}", plain(seed)));
    }
    out.push(when.join(", "));
    if let Some(Js::Num(spent)) = field("costMicrodollars")
        && let Some(spent) = spent.as_f64().filter(|spent| *spent > 0.0)
    {
        out.push(format!("cost: {}", cost_text(spent)));
    }
    if let Some(error) = field("error") {
        out.push(format!("error: {}", plain(error)));
    }
    if let Some(returned) = field("returned") {
        let json = returned.get("json").and_then(Js::as_str).map_or_else(|| returned.get("value").unwrap_or(returned).to_json(), str::to_string);
        out.push(format!("returned: {}", cut_json(json, &mut cut)));
    }
    if Js::is_true(field("cancelRequested")) {
        out.push(format!("cancel requested{}", field("cancelReason").map(|r| format!(": {}", plain(r))).unwrap_or_default()));
    }
    if let Some(chain) = field("chain").and_then(Js::as_array).filter(|c| !c.is_empty()) {
        out.push(format!("caused by the writes of runs: {}", chain.iter().map(plain).collect::<Vec<_>>().join(", ")));
    }

    if let Some(by) = field("firedBy") {
        out.push(format!("fired by run {} at {}", plain(by.get("run").unwrap_or(&Js::Null)), plain(by.get("at").unwrap_or(&Js::Null))));
    }
    if let Some(error) = field("firedError") {
        out.push(format!("fired runs could not be listed: {}", plain(error)));
    }
    for fired in field("fired").and_then(Js::as_array).unwrap_or_default() {
        let function = match fired.get("function") {
            Some(Js::Str(function)) => function.as_str(),
            _ => "unknown: its row could not be read",
        };
        out.push(format!("fired run {} ({function})", plain(fired.get("run").unwrap_or(&Js::Null))));
    }

    match field("event") {
        Some(event) => match event.get("arrival") {
            Some(arrival) => event_lines(event, arrival, typing, &mut out, &mut cut),
            None => out.push(format!("event: {}", value(event, &mut cut))),
        },
        None => out.push("event: none".into()),
    }

    match field("writeRecords").and_then(Js::as_array) {
        Some(writes) if !writes.is_empty() => {
            out.push(format!("writes ({}):", word("writes")));
            for write in writes {
                out.push(format!("  {}", write_line(write, &mut cut)));
            }
        }
        _ => out.push(format!("writes: {}", field("writes").map(plain).unwrap_or_else(|| "0".into()))),
    }

    match field("trace").and_then(Js::as_array) {
        Some(trace) if !trace.is_empty() => {
            out.push(format!("trace ({}):", trace.len()));
            for line in trace_lines(&trace, &word("file"), &mut cut) {
                out.push(format!("  {line}"));
            }
        }
        Some(_) => out.push("trace: empty".into()),
        None => out.push(format!("trace: {} entries, which this store does not hand back", word("traceEntries"))),
    }

    for leaf in field("parked").and_then(Js::as_array).unwrap_or_default() {
        let get = |k: &str| leaf.get(k).filter(|v| !matches!(v, Js::Null)).map(plain);
        out.push(format!("parked: {} on {}{}", get("address").unwrap_or_default(), get("reason").unwrap_or_default(), get("wakeAt").map(|w| format!(" until {w}")).unwrap_or_default()));
    }
    for wait in field("stranded").and_then(Js::as_array).unwrap_or_default() {
        out.push(format!("stranded: {}", wait.get("says").map(plain).unwrap_or_default()));
    }

    let attempts = field("attempts").and_then(Js::as_array).unwrap_or_default();
    if attempts.len() > 1 {
        out.push("attempts:".into());
        for attempt in attempts {
            let get = |k: &str| attempt.get(k).filter(|v| !matches!(v, Js::Null)).map(plain);
            let error = get("error").map(|e| format!(": {e}")).unwrap_or_default();
            out.push(format!("  {} {}, started {}, {} writes{error}", get("attempt").unwrap_or_default(), get("status").unwrap_or_default(), get("startedAt").unwrap_or_default(), get("writes").unwrap_or_else(|| "0".into())));
        }
    }
    if cut {
        out.push(cut_note());
    }
    out.join("\n")
}

/// A run's cost as the cap's messages print money (`$0.0025`); a total too small for their four places
/// is printed to its first two digits that are not zero, so a cost is never shown as nothing.
fn cost_text(microdollars: f64) -> String {
    let shown = movement_engine::ledger::format_usd(microdollars);
    if shown.trim_start_matches("$0.").chars().any(|digit| digit != '0') {
        return shown;
    }
    let dollars = microdollars / 1_000_000.0;
    let places = (-dollars.log10()).ceil() as usize + 1;
    let fixed = format!("{dollars:.places$}");
    format!("${}", fixed.trim_end_matches('0'))
}

fn event_lines(event: &Js, arrival: &Js, typing: &Typing, out: &mut Vec<String>, cut: &mut bool) {
    let get = |js: &Js, k: &str| js.get(k).filter(|v| !matches!(v, Js::Null)).map(plain);
    let occurred = get(event, "occurredAt").map(|at| format!(", occurred {at}")).unwrap_or_default();
    out.push(format!("event: an arrival on {} of {}{occurred}", get(arrival, "edge").unwrap_or_default(), get(arrival, "adapterType").unwrap_or_default()));
    if let Some(about) = arrival.get("about").filter(|a| !matches!(a, Js::Null)) {
        out.push(format!("  about: {} {}", get(about, "recordType").unwrap_or_default(), get(about, "externalId").unwrap_or_default()));
    }
    if let Err(why) = typing {
        out.push(format!("  (every field shown, raw and typed: the module could not say which its record types declare: {why})"));
    }
    for (record, how) in records_of(arrival) {
        let record_type = get(&record, "recordType").unwrap_or_default();
        let declared = typing.as_ref().map(|types| types.get(&record_type));
        let about = match &declared {
            Ok(Some(Declared { about: Some(about), .. })) => format!(" {about}"),
            _ => String::new(),
        };
        out.push(format!("  {how} {record_type} {}:{about}", get(&record, "recordId").unwrap_or_default()));
        let fields = match record.get("fields") {
            Some(Js::Obj(fields)) => fields.clone(),
            _ => Obj::new(),
        };
        let shown: Vec<(String, &Js)> = match declared {
            Ok(Some(declared)) => declared.fields.iter().filter_map(|(name, key)| fields.get(key).or_else(|| fields.get(name)).map(|v| (name.clone(), v))).collect(),
            Ok(None) => {
                out.push(format!("    (every field shown: its module declares no record type {record_type})"));
                fields.iter().map(|(k, v)| (k.clone(), v)).collect()
            }
            Err(_) => fields.iter().map(|(k, v)| (k.clone(), v)).collect(),
        };
        for (name, field) in shown {
            out.push(format!("    {name}: {}", value(field, cut)));
        }
        if let Some(unknown) = record.get("unknown").and_then(Js::as_array).filter(|u| !u.is_empty()) {
            out.push(format!("    unknown (its module could not read them): {}", unknown.iter().map(plain).collect::<Vec<_>>().join(", ")));
        }
    }
}

/// One write as `runs show` and `run` list it (`writeRecords`): what was
/// done, to which module's record type and record, the values it set, and
/// the engine's note on it.
/// `cut` is set when a value was cut (`cut_note` says so once).
pub fn write_line(write: &Js, cut: &mut bool) -> String {
    let get = |k: &str| write.get(k).filter(|v| !matches!(v, Js::Null)).map(plain);
    let action = get("action").unwrap_or_default();
    let record_type = get("recordType").unwrap_or_default();
    let values = write.get("values").map(|v| format!(": {}", value(v, cut))).unwrap_or_default();
    // A write into the run's own graph (`graph<…> {}`) reaches no system,
    // so it is never committed, and says where it went instead.
    if get("adapter").as_deref() == Some(movement_engine::local::LOCAL_ADAPTER_TYPE) {
        return format!("{action} {record_type} in the run's own graph{values}");
    }
    let rehearsed = if Js::is_false(write.get("committed")) { " (not committed)" } else { "" };
    let record_id = get("recordId").map(|id| format!(" {id}")).unwrap_or_default();
    let note = write.get("note").and_then(Js::as_str).map(|note| format!(" ({})", cut_json(note.to_string(), cut))).unwrap_or_default();
    format!("{action} {} {record_type}{record_id}{rehearsed}{values}{note}", get("adapter").unwrap_or_default())
}

/// What a text says, once, after a value `write_line` or `value` cut.
pub fn cut_note() -> String {
    format!("(a value over {VALUE_CHARS} characters is cut; --json shows it whole)")
}

/// The trace a line per entry. A recorded entry (docs/contracts/run-trace.md)
/// starts with where its statement is written, `<file>:<line>`: the file by
/// the import path the latest `recording` entry names it at, the run's own
/// file (`root_file`) for the root.
pub fn trace_lines(trace: &[Js], root_file: &str, cut: &mut bool) -> Vec<String> {
    let mut files: Vec<(String, String)> = Vec::new();
    let mut lines = Vec::with_capacity(trace.len());
    for entry in trace {
        if entry.get("kind").and_then(Js::as_str) == Some("recording") {
            files = entry
                .get("files")
                .and_then(Js::as_array)
                .unwrap_or_default()
                .iter()
                .map(|file| {
                    let name = file.get("path").and_then(Js::as_str).unwrap_or(root_file).to_string();
                    (file.get("file").and_then(Js::as_str).unwrap_or_default().to_string(), name)
                })
                .collect();
        }
        let line = trace_line(entry, cut);
        let placed = entry.get("place").and_then(|place| {
            let file = place.get("file").and_then(Js::as_str)?;
            let name = files.iter().find(|(hash, _)| hash == file).map_or(file, |(_, name)| name.as_str());
            Some(format!("{name}:{}", place.get("line").map(plain)?))
        });
        lines.push(match placed {
            Some(at) => format!("{at}  {line}"),
            None => line,
        });
    }
    lines
}

/// A recorded value (`{value, cuts?, unrecorded?}`): its JSON, then each
/// cut, prefixed by where it was made when not the whole value.
fn recorded(recorded: &Js, cut: &mut bool) -> String {
    if let Some(why) = recorded.get("unrecorded").and_then(Js::as_str) {
        return format!("<unrecorded: {why}>");
    }
    let mut shown = value(recorded.get("value").unwrap_or(&Js::Null), cut);
    for made in recorded.get("cuts").and_then(Js::as_array).unwrap_or_default() {
        let at = made.get("at").and_then(Js::as_str).unwrap_or_default();
        let at = if at.is_empty() { String::new() } else { format!("{at} ") };
        match (made.get("chars"), made.get("items")) {
            (Some(chars), _) => shown.push_str(&format!(" ({at}cut from {} characters)", plain(chars))),
            (_, Some(items)) => shown.push_str(&format!(" ({at}cut from {} items)", plain(items))),
            _ => {}
        }
    }
    shown
}

/// `name: value, …` of a recorded entry's values by name.
fn recorded_by_name(values: &Js, separator: &str, cut: &mut bool) -> String {
    match values {
        Js::Obj(members) => members.iter().map(|(name, value)| format!("{name}{separator}{}", recorded(value, cut))).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    }
}

/// One trace entry: its kind, then what it says.
fn trace_line(entry: &Js, cut: &mut bool) -> String {
    let get = |k: &str| entry.get(k).filter(|v| !matches!(v, Js::Null)).map(plain).unwrap_or_default();
    let member = |k: &str| entry.get(k).filter(|v| !matches!(v, Js::Null));
    match entry.get("kind").and_then(Js::as_str).unwrap_or("?") {
        "gate" => match member("reads").filter(|reads| matches!(reads, Js::Obj(members) if !members.is_empty())) {
            Some(reads) => format!("if: {} ({})", get("outcome"), recorded_by_name(reads, " = ", cut)),
            None => format!("if: {}", get("outcome")),
        },
        "block" => {
            let mut line = format!("block {}: {} landings", get("root"), get("positions"));
            if let Some(recorded) = member("recorded") {
                line.push_str(&format!(" ({} recorded)", plain(recorded)));
            }
            // A head that read its module a page at a time.
            if let Some(pages) = member("pages") {
                let pages = plain(pages);
                line.push_str(&format!(", read in {pages} {}", if pages == "1" { "page" } else { "pages" }));
            }
            line
        }
        "recording" => format!("recording: {}", get("level")),
        "statement" => "statement".to_string(),
        "assign" => match member("value") {
            Some(value) => format!("set {} = {}", get("name"), recorded(value, cut)),
            None => format!("set {}", get("name")),
        },
        "call" => match member("args") {
            Some(args) => format!("call {}({})", get("callee"), recorded_by_name(args, ": ", cut)),
            None => format!("call {}", get("callee")),
        },
        "return" => match member("value") {
            Some(value) => format!("return from {}: {}", get("callee"), recorded(value, cut)),
            None => format!("return from {}", get("callee")),
        },
        "write" => {
            // A refusal the program handled is a failed write that says so,
            // by the kind its module gave (docs/contracts/run-trace.md).
            let mut line = match member("refused") {
                Some(kind) => format!("write refused ({})", plain(kind)),
                None => format!("write {}", get("outcome")),
            };
            // The graph the run built that it went into: its binding, then
            // each edge walked (`bag/entries`).
            if let Some(into) = member("into") {
                let edges: String = into.get("path").and_then(Js::as_array).unwrap_or_default().iter().map(|edge| format!("/{}", plain(edge))).collect();
                line.push_str(&format!(" into {}{edges}", into.get("name").map(plain).unwrap_or_default()));
            }
            if let Some(Js::Obj(modes)) = member("modes") {
                line.push_str(&format!(" [{}]", modes.iter().map(|(field, mode)| format!("{field}: {}", plain(mode))).collect::<Vec<_>>().join(", ")));
            }
            if let Some(values) = member("values") {
                line.push_str(&format!(" {}", recorded(values, cut)));
            }
            if let Some(error) = member("error") {
                line.push_str(&format!(": {}", recorded(error, cut)));
            }
            line
        }
        "failure" => match member("message") {
            Some(message) => format!("failed {}: {}", get("code"), recorded(message, cut)),
            None => format!("failed {}", get("code")),
        },
        "parked" => "waits here (the run parks)".to_string(),
        // A shuffle's or a sample's answer is the place each member came from.
        "random" => format!("random {}: {} (seed {}; drew {} after {})", get("call"), value(entry.get("answer").unwrap_or(&Js::Null), cut), get("seed"), get("draws"), get("from")),
        "values_left_out" => format!("values left out of {} steps (the run's value budget was spent)", get("steps")),
        "warning" => format!("warning {}: {}", get("code"), get("message")),
        "field_miss" => format!("field miss: {}.{} read null; the record has {}", get("binding"), get("field"), entry.get("available").and_then(Js::as_array).unwrap_or_default().iter().map(plain).collect::<Vec<_>>().join(", ")),
        "ai" => {
            let answered = if Js::is_true(entry.get("hasValue")) { "answered" } else { "no answer" };
            format!("AI {} ({answered}): {}", get("model"), value(entry.get("prompt").unwrap_or(&Js::Null), cut))
        }
        // An entry this text does not know by kind (a plugin's, an
        // extraction's) shows its members as they are; its place leads the
        // line.
        other => {
            let members: Vec<String> = match entry {
                Js::Obj(members) => members.iter().filter(|(k, _)| !matches!(k.as_str(), "kind" | "address" | "place")).map(|(k, v)| format!("{k} {}", value(v, cut))).collect(),
                _ => Vec::new(),
            };
            format!("{other}: {}", members.join(", "))
        }
    }
}

/// A text as itself, anything else as JSON.
fn plain(js: &Js) -> String {
    match js {
        Js::Str(s) => s.clone(),
        other => other.to_json(),
    }
}

/// A value as JSON, cut past VALUE_CHARS characters.
fn value(js: &Js, cut: &mut bool) -> String {
    cut_json(js.to_json(), cut)
}

fn cut_json(json: String, cut: &mut bool) -> String {
    match json.char_indices().nth(VALUE_CHARS) {
        Some((at, _)) => {
            *cut = true;
            format!("{}…", &json[..at])
        }
        None => json,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run() -> Js {
        Js::parse(
            br#"{"runId":"r1","file":"billing","movement":"Payment Failed","status":"failed","startedAt":"t0","finishedAt":"t1","attempt":2,"deliveryId":null,"languageVersion":"0.14.2",
            "event":{"adapterType":"stripe","triggerType":"arrival","occurredAt":"t-1","arrival":{"adapterType":"stripe","edge":"Changes",
              "landing":{"recordId":"evt_1","recordType":"InvoiceChange","fields":{"id":"evt_1","type":"invoice.payment_failed","object":{"id":"in_1","amount_due":49000},"Id":"evt_1","Kind":"payment_failed"}},
              "parents":[{"recordId":"in_1","recordType":"Invoice","fields":{"id":"in_1","amount_due":490,"Id":"in_1","Amount Due":490}}],
              "about":{"recordType":"Invoice","externalId":"in_1"}}},
            "chain":[],"writes":1,"writeRecords":[{"adapter":"slack","recordType":"Message","recordId":"C1:1","action":"create","committed":true,"values":{"Message":"hello"}}],
            "error":"no plan for kwame@example.com","returned":null,"traceEntries":3,
            "trace":[{"kind":"gate","outcome":false},{"kind":"block","root":"chat-[ch:Channels WHERE ch.Name == \"accounts\"]->","positions":1},{"kind":"plugin","plugin":"render","ms":3}],
            "parked":[],"stranded":[],
            "attempts":[{"attempt":1,"status":"failed","startedAt":"s0","writes":0,"error":"CRM answered 503"},{"attempt":2,"status":"failed","startedAt":"t0","writes":1,"error":"no plan for kwame@example.com"}],
            "cancelRequested":false,"cancelReason":null}"#,
        )
        .unwrap()
    }

    fn fields(names: &[(&str, &str)]) -> Vec<(String, String)> {
        names.iter().map(|(name, key)| (name.to_string(), key.to_string())).collect()
    }

    /// A module whose types are keyed by its own ids, which differ from the
    /// names they show.
    fn keyed_schema() -> Js {
        Js::parse(
            br#"{"positions":{
              "tblBoard":{"displayName":"Board","description":"A board. More.","properties":{"Owner":"text"},"fieldIds":{"Owner":"fOwner"},"edges":{}},
              "tblNote":{"displayName":"Note","properties":{"Text":"text"},"edges":{}}},
             "collections":{},"writableRoots":{}}"#,
        )
        .unwrap()
    }

    /// A record's stamp is the key its module gives its type, or, from a
    /// module not yet released for ids, the name that type shows.
    #[test]
    fn a_stamp_names_the_type_whether_it_is_the_types_key_or_its_name() {
        let declared = declared_in(&keyed_schema(), &["tblBoard", "Note", "Missing"]).unwrap();
        assert_eq!(declared.keys().map(String::as_str).collect::<Vec<_>>(), ["Note", "tblBoard"]);
        assert_eq!(declared["tblBoard"].fields, fields(&[("Owner", "fOwner")]));
        assert_eq!(declared["tblBoard"].about.as_deref(), Some("A board"));
        assert_eq!(declared["Note"].fields, fields(&[("Text", "Text")]));
    }

    /// Two tables of one connection that show one name: a stamp that is the
    /// name does not say which declares the record's fields, so none is shown
    /// as declared.
    #[test]
    fn a_stamp_that_is_a_name_two_types_show_declares_nothing_and_says_so() {
        let schema = Js::parse(
            br#"{"positions":{"tblE":{"displayName":"Deals","properties":{"Stage":"text"},"edges":{}},"tblD":{"displayName":"Deals","properties":{"Amount":"text"},"edges":{}}},"collections":{},"writableRoots":{}}"#,
        )
        .unwrap();
        let why = declared_in(&schema, &["Deals"]).err().expect("two types show it");
        assert!(why.contains("'tblE'") && why.contains("'tblD'"), "{why}");
        assert_eq!(declared_in(&schema, &["tblD"]).unwrap()["tblD"].fields, fields(&[("Amount", "Amount")]));
    }

    fn typed() -> Typing {
        let mut types = BTreeMap::new();
        types.insert("InvoiceChange".to_string(), Declared { about: None, fields: fields(&[("Id", "Id"), ("Kind", "Kind")]) });
        types.insert("Invoice".to_string(), Declared { about: Some("An invoice; amounts in major units of its `Currency`".into()), fields: fields(&[("Id", "Id"), ("Amount Due", "Amount Due")]) });
        Ok(types)
    }

    #[test]
    fn a_run_is_its_status_error_the_typed_fields_of_each_record_once_and_a_line_per_write_and_trace_entry() {
        let shown = text(&run(), &typed());
        assert_eq!(
            shown,
            [
                "run r1: billing:Payment Failed failed (attempt 2)",
                "started t0, finished t1, language 0.14.2",
                "error: no plan for kwame@example.com",
                "event: an arrival on Changes of stripe, occurred t-1",
                "  about: Invoice in_1",
                "  landed InvoiceChange evt_1:",
                "    Id: \"evt_1\"",
                "    Kind: \"payment_failed\"",
                "  carried Invoice in_1: An invoice; amounts in major units of its `Currency`",
                "    Id: \"in_1\"",
                "    Amount Due: 490",
                "writes (1):",
                "  create slack Message C1:1: {\"Message\":\"hello\"}",
                "trace (3):",
                "  if: false",
                "  block chat-[ch:Channels WHERE ch.Name == \"accounts\"]->: 1 landings",
                "  plugin: plugin \"render\", ms 3",
                "attempts:",
                "  1 failed, started s0, 0 writes: CRM answered 503",
                "  2 failed, started t0, 1 writes: no plan for kwame@example.com",
            ]
            .join("\n")
        );
    }

    /// The run's cost, from the store's total, in the form the cost cap's messages print money; none for a run
    /// that spent nothing.
    #[test]
    fn a_run_that_spent_shows_its_cost() {
        let costing = |microdollars: f64| {
            let Js::Obj(mut run) = run() else { panic!("a run") };
            run.insert("costMicrodollars".into(), Js::Num(serde_json::Number::from_f64(microdollars).unwrap()));
            text(&Js::Obj(run), &typed())
        };
        let shown = costing(2500.0);
        assert!(shown.starts_with("run r1: billing:Payment Failed failed (attempt 2)\nstarted t0, finished t1, language 0.14.2\ncost: $0.0025\nerror: "), "{shown}");
        assert!(!costing(0.0).contains("cost:"));
        // A total too small for the cap's four places still never reads as zero.
        for (microdollars, line) in [(49.0, "cost: $0.000049"), (5.0, "cost: $0.000005"), (0.4, "cost: $0.0000004"), (1234.0, "cost: $0.0012")] {
            assert!(costing(microdollars).contains(&format!("\n{line}\n")), "{microdollars}: {}", costing(microdollars));
        }
        assert!(!text(&run(), &typed()).contains("cost:"));
    }

    #[test]
    fn a_field_its_module_keys_by_id_is_shown_by_its_name() {
        let mut types = BTreeMap::new();
        types.insert("InvoiceChange".to_string(), Declared { about: None, fields: fields(&[("Event Type", "type")]) });
        let shown = text(&run(), &Ok(types));
        assert!(shown.contains("  landed InvoiceChange evt_1:\n    Event Type: \"invoice.payment_failed\"\n"), "{shown}");
        assert!(shown.contains("    (every field shown: its module declares no record type Invoice)"), "{shown}");
    }

    #[test]
    fn a_module_that_cannot_describe_itself_shows_every_field_and_says_why() {
        let shown = text(&run(), &Err("the server is down".into()));
        assert!(shown.contains("(every field shown, raw and typed: the module could not say which its record types declare: the server is down)"), "{shown}");
        assert!(shown.contains("    object: {\"id\":\"in_1\",\"amount_due\":49000}\n"), "{shown}");
    }

    #[test]
    fn a_write_into_the_runs_own_graph_says_so_and_a_rehearsed_one_is_marked() {
        let line = |json: &str| write_line(&Js::parse(json.as_bytes()).unwrap(), &mut false);
        assert_eq!(line(r#"{"adapter":"local","recordType":"people","recordId":null,"action":"create","committed":false,"values":{"name":"Priya"}}"#), r#"create people in the run's own graph: {"name":"Priya"}"#);
        assert_eq!(line(r#"{"adapter":"airtable","recordType":"Digests","recordId":"rec1","action":"create","committed":false,"values":{"Date":"d"}}"#), r#"create airtable Digests rec1 (not committed): {"Date":"d"}"#);
        assert_eq!(line(r#"{"adapter":"slack","recordType":"Message","recordId":null,"action":"create","committed":true,"values":{}}"#), "create slack Message: {}");
        assert_eq!(
            line(r#"{"adapter":"crm","recordType":"Company","recordId":"c3","action":"create","committed":true,"values":{"Name":"Acme"},"note":"judge unavailable: down; created rather than merged"}"#),
            r#"create crm Company c3: {"Name":"Acme"} (judge unavailable: down; created rather than merged)"#
        );
    }

    #[test]
    fn a_long_value_is_cut_once_said() {
        let mut run = run();
        if let Js::Obj(fields) = &mut run {
            fields.insert("returned".into(), Js::Obj(crate::obj! { "value" => Js::str("x".repeat(400)) }));
        }
        let shown = text(&run, &typed());
        assert!(shown.contains(&format!("returned: \"{}…", "x".repeat(VALUE_CHARS - 1))), "{shown}");
        assert!(shown.ends_with("(a value over 300 characters is cut; --json shows it whole)"), "{shown}");
    }

    #[test]
    fn a_recorded_trace_shows_each_step_at_its_file_and_line() {
        let trace = Js::parse(
            br#"[{"kind":"recording","traceVersion":1,"level":"values","files":[{"file":"sha256:aa","path":null},{"file":"sha256:bb","path":"lib/greeting"}]},
             {"kind":"statement","address":"s0","place":{"file":"sha256:aa","line":6,"col":3}},
             {"kind":"call","callee":"greeting","frame":"s0.c0","args":{"word":{"value":"Welcome"}},"address":"s0","place":{"file":"sha256:aa","line":6,"col":3}},
             {"kind":"statement","address":"s0.c0.s0","place":{"file":"sha256:bb","line":2,"col":3}},
             {"kind":"return","callee":"greeting","frame":"s0.c0","value":{"value":"Welcome Vireo"},"address":"s0","place":{"file":"sha256:aa","line":6,"col":3}},
             {"kind":"assign","name":"line","value":{"value":"Welcome Vireo"},"address":"s0","place":{"file":"sha256:aa","line":6,"col":3}},
             {"kind":"gate","outcome":true,"reads":{"line":{"value":"Welcome Vireo"}},"address":"s1","place":{"file":"sha256:aa","line":7,"col":7}},
             {"kind":"write","outcome":"failed","modes":{"Name":"fill"},"error":{"value":"Name taken"},"address":"s1.b0.s0","place":{"file":"sha256:aa","line":8,"col":5}},
             {"kind":"write","outcome":"not_landed","writeIndex":0,"into":{"name":"bag","path":["entries"]},"values":{"value":{"name":"a"}},"address":"s2","place":{"file":"sha256:aa","line":9,"col":3}},
             {"kind":"write","outcome":"not_landed","writeIndex":1,"into":{"name":"h","path":[]},"address":"s3","place":{"file":"sha256:aa","line":10,"col":3}},
             {"kind":"block","root":"map","positions":48,"recorded":20,"address":"s4.c0","place":{"file":"sha256:aa","line":11,"col":3}},
             {"kind":"values_left_out","steps":2}]"#,
        )
        .unwrap();
        let mut run = run();
        if let Js::Obj(fields) = &mut run {
            fields.insert("file".into(), Js::str("main"));
            fields.insert("trace".into(), trace);
        }
        let shown = text(&run, &typed());
        let expected = [
            "trace (12):",
            "  recording: values",
            "  main:6  statement",
            "  main:6  call greeting(word: \"Welcome\")",
            "  lib/greeting:2  statement",
            "  main:6  return from greeting: \"Welcome Vireo\"",
            "  main:6  set line = \"Welcome Vireo\"",
            "  main:7  if: true (line = \"Welcome Vireo\")",
            "  main:8  write failed [Name: fill]: \"Name taken\"",
            "  main:9  write not_landed into bag/entries {\"name\":\"a\"}",
            "  main:10  write not_landed into h",
            "  main:11  block map: 48 landings (20 recorded)",
            "  values left out of 2 steps (the run's value budget was spent)",
        ]
        .join("\n");
        assert!(shown.contains(&expected), "{shown}");
    }

    /// A handled refusal is traced under every recording option: with none it
    /// has no place, so its line leads with no file; at `values` it carries
    /// the module's error, after a colon. A refusal no handler took is a
    /// failed write, as before.
    #[test]
    fn runs_show_prints_a_handled_refusal() {
        let trace = Js::parse(
            r#"[{"kind":"write","outcome":"failed","refused":"LegalHold"},
             {"kind":"recording","traceVersion":2,"level":"values","files":[{"file":"sha256:aa","path":null}]},
             {"kind":"write","outcome":"failed","refused":"LegalHold","error":{"value":"Remote adapter error for method \"updateRecord\": write_not_applied (LegalHold) — Held for case C-7"},"address":"s0","place":{"file":"sha256:aa","line":6,"col":3}},
             {"kind":"write","outcome":"failed","error":{"value":"Remote adapter error for method \"updateRecord\": write_not_applied (LegalHold) — Held for case C-7"},"address":"s1","place":{"file":"sha256:aa","line":9,"col":3}}]"#.as_bytes(),
        )
        .unwrap();
        let mut run = run();
        if let Js::Obj(fields) = &mut run {
            fields.insert("file".into(), Js::str("main"));
            fields.insert("trace".into(), trace);
        }
        let shown = text(&run, &typed());
        let expected = [
            "trace (4):",
            "  write refused (LegalHold)",
            "  recording: values",
            "  main:6  write refused (LegalHold): \"Remote adapter error for method \\\"updateRecord\\\": write_not_applied (LegalHold) — Held for case C-7\"",
            "  main:9  write failed: \"Remote adapter error for method \\\"updateRecord\\\": write_not_applied (LegalHold) — Held for case C-7\"",
        ]
        .join("\n");
        assert!(shown.contains(&expected), "{shown}");
    }

    #[test]
    fn a_parked_step_reads_as_a_wait_and_not_as_a_condition() {
        let trace = Js::parse(br#"[{"kind":"recording","traceVersion":1,"level":"places","files":[{"file":"sha256:aa","path":null}]},
             {"kind":"parked","address":"s2","place":{"file":"sha256:aa","line":10,"col":3}}]"#)
        .unwrap();
        let mut run = run();
        if let Js::Obj(fields) = &mut run {
            fields.insert("file".into(), Js::str("main"));
            fields.insert("trace".into(), trace);
        }
        let shown = text(&run, &typed());
        assert!(shown.contains("\n  main:10  waits here (the run parks)"), "{shown}");
        assert!(!shown.contains("if: false"), "{shown}");
    }

    #[test]
    fn a_trace_stored_at_version_1_is_still_shown() {
        // A run recorded before the `fired` kind existed keeps the version it
        // was written at; no reader refuses it.
        let trace = Js::parse(
            br#"[{"kind":"recording","traceVersion":1,"level":"places","files":[{"file":"sha256:aa","path":null}]},
             {"kind":"statement","address":"s0","place":{"file":"sha256:aa","line":3,"col":3}},
             {"kind":"write","outcome":"landed","address":"s1","place":{"file":"sha256:aa","line":4,"col":3}},
             {"kind":"failure","code":"MOVENG_RUNTIME","address":"s2","place":{"file":"sha256:aa","line":5,"col":3}}]"#,
        )
        .unwrap();
        let mut run = run();
        if let Js::Obj(fields) = &mut run {
            fields.insert("file".into(), Js::str("main"));
            fields.insert("trace".into(), trace);
        }
        let shown = text(&run, &typed());
        assert!(shown.contains("trace (4):\n  recording: places\n  main:3  statement\n  main:4  write landed"), "{shown}");
    }

    #[test]
    fn a_cut_value_says_where_and_from_how_long() {
        let value = Js::parse(br#"{"value":["xx"],"cuts":[{"at":"","items":500},{"at":"/0","chars":3000}]}"#).unwrap();
        assert_eq!(recorded(&value, &mut false), r#"["xx"] (cut from 500 items) (/0 cut from 3000 characters)"#);
        assert_eq!(recorded(&Js::parse(br#"{"value":null,"unrecorded":"a function"}"#).unwrap(), &mut false), "<unrecorded: a function>");
    }
}
