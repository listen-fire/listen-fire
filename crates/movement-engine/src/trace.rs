//! The run's decision trace (expression.ts's `MovementTraceEntry`): the
//! kinds this engine emits so far, and the buffer a flow keeps them in.
//!
//! The host sees the trace as the run goes, a statement at a time, as the
//! TypeScript engine publishes it (run.ts `interpretBody`): a flow buffers
//! what its statement traces, and the run hands the host its own flow's
//! buffer in one `trace.append` after each statement that traced anything,
//! and once more as the segment ends (a park, a failure). A flow other than
//! the run's (a `parallel` arm) will keep its own buffer until it joins,
//! then splice it into the run's in arm order.
//!
//! A host's recording option (crate::recording) places each entry and adds
//! the kinds a debugger steps through; with none, the trace is as it was.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use movement_parser::ast::FieldWriteMode;

use crate::env;
use crate::js::{self, Js};
use crate::recording::{Level, RecordedValue, TRACE_VERSION, Traced};

#[derive(Debug, Clone)]
pub enum TraceEntry {
    /// Something the run went past: its code, and its text (absent where
    /// the recording option strips it).
    Warning { code: String, message: Option<String> },
    /// One `if` arm's condition, evaluated; (at `values`) each name it read,
    /// with its value.
    Gate { outcome: bool, reads: Option<Vec<(Rc<str>, RecordedValue)>> },
    /// A null read of a field a raw-payload position does not carry, with
    /// the first 30 keys it does (absent where the recording option strips
    /// them).
    FieldMiss { binding: String, field: String, available: Option<Vec<String>> },
    /// A traversal block's head, as written, and how many landings it
    /// yielded: the body runs once per landing. Recorded, a traversal's
    /// also says how many of its iterations the trace records and (at
    /// `values`) those iterations' landings. A head that read a module a
    /// page at a time says how many pages it asked for.
    Block { root: String, positions: usize, recorded: Option<usize>, landed: Option<Vec<RecordedValue>>, pages: Option<usize> },
    /// A collection built-in's account of its members, recorded: a `block`
    /// as a walk's is (`root` the built-in's name), how many members it ran
    /// and how many of them the trace follows. Recording's own: from
    /// `places` on, and it asks for no hand-over of its own.
    Members { root: &'static str, positions: usize, recorded: usize },
    /// One extraction call, or the call a stage skipped (crate::extract):
    /// its members as extraction.ts writes them, in its order.
    Extraction(Members),
    /// One plugin invocation, a stage's or a plain call's.
    Plugin(Members),
    /// One `READ(file)`: the file's name and type, and its text's length or
    /// why there is none.
    Read(Members),
    /// One `CHUNKS(…)`: how many pieces, each one's size, the mode, and in
    /// the entities mode each piece's estimate.
    Chunks(Members),
    /// One call that draws at random (crate::random): the call, the run's
    /// seed, how many numbers the run had drawn before it, how many it drew,
    /// and its answer (a shuffle's or a sample's as the place in the list
    /// each member came from, so no member's data is in it).
    Random(Members),
    /// A recorded segment's opening (crate::recording): the level it records
    /// at and the files its places name, each by its text's hash, with the
    /// import path it is linked at (none for the root).
    Recording { level: Level, files: Vec<(Rc<str>, Option<String>)> },
    /// A statement starts.
    Statement,
    /// A name bound, and (at `values`) what to.
    Assign { name: String, value: Option<RecordedValue> },
    /// A function entered: the body it runs is under `frame`; (at `values`)
    /// its arguments by parameter.
    Call { callee: String, frame: String, args: Option<Vec<(String, RecordedValue)>> },
    /// A function returned to its caller (one that threw traces none); (at
    /// `values`) what it returned.
    Return { callee: String, frame: String, value: Option<RecordedValue> },
    /// A write: whether it landed, each field's mode as written (program
    /// text), and (at `values`) what it wrote or why it failed. `index` is
    /// its record's position in the segment's `writes` (none for a write
    /// that stored no record, a failed one); it is the run's arrival number
    /// until the hand-over renumbers it into the ledger's program order.
    /// `into` names the graph a write into one the run built went into.
    /// `refused` names the kind a system refused the write with, where the
    /// write's handler took it: traced whatever the recording option.
    Write {
        outcome: WriteOutcome,
        refused: Option<String>,
        index: Option<usize>,
        into: Option<WrittenInto>,
        modes: Vec<(String, FieldWriteMode)>,
        values: Option<RecordedValue>,
        error: Option<RecordedValue>,
    },
    /// A `fire` asked its host to start a run of `function`: the run it
    /// started (none in a rehearsal, which asks nothing), and (at `values`)
    /// the arguments it was handed, in its parameters' order.
    Fired { function: String, run: Option<String>, arguments: Option<Vec<RecordedValue>> },
    /// Where a thrown failure first left a statement: its code, and (at
    /// `values`) its message.
    Failure { code: String, message: Option<RecordedValue> },
    /// The run waited here: the segment ends, the run parked. Recorded
    /// instead of the `gate` a host with no recording option reads at a park
    /// (a gate that was never a condition).
    Parked,
    /// How many steps of the segment were recorded without their values,
    /// the run's value budget spent: the segment's last entry.
    ValuesLeftOut { steps: usize },
}

/// The graph the run built that a write went into: the binding its path
/// starts from (`bag`), and the edges it walks from there, in order
/// (`["entries"]`). A name, not data: traced from `places` on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenInto {
    pub name: String,
    pub path: Vec<String>,
}

/// How a write ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOutcome {
    /// Its record is committed.
    Landed,
    /// It ran but nothing was committed (a rehearsal; a run-built record).
    NotLanded,
    /// The statement threw.
    Failed,
}

impl WriteOutcome {
    fn word(self) -> &'static str {
        match self {
            WriteOutcome::Landed => "landed",
            WriteOutcome::NotLanded => "not_landed",
            WriteOutcome::Failed => "failed",
        }
    }
}

/// A field's write mode as the program spells it.
fn mode_word(mode: FieldWriteMode) -> &'static str {
    match mode {
        FieldWriteMode::Fill => "fill",
        FieldWriteMode::Append => "append",
        FieldWriteMode::AppendMissing => "append-missing",
    }
}

/// `{param: RecordedValue}`, in the order given.
pub(crate) fn recorded_by_name<N: AsRef<str>>(values: &[(N, RecordedValue)]) -> Js {
    let mut object = js::JsObject::new();
    for (name, value) in values {
        object.set(name.as_ref().to_string(), value.to_js());
    }
    Js::object(object)
}

/// An entry's members (all but `kind`), in the order the TypeScript writes
/// them: the trace is persisted as JSON, and its key order is the reader's.
#[derive(Debug, Clone, Default)]
pub struct Members(Vec<(String, Js)>);

impl Members {
    /// `entry[key] = value`: a key already there keeps its place.
    pub fn set(&mut self, key: &str, value: Js) {
        js::set_entry(&mut self.0, key.to_string(), value);
    }

    pub fn get(&self, key: &str) -> Option<&Js> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// The members of `other`, after these.
    pub fn extend(&mut self, other: Members) {
        for (key, value) in other.0 {
            self.set(&key, value);
        }
    }

    /// These members but `keys`.
    pub fn without(&self, keys: &[&str]) -> Members {
        Members(self.0.iter().filter(|(key, _)| !keys.contains(&key.as_str())).cloned().collect())
    }
}

/// The warnings whose text is the engine's own, never the run's data: kept
/// where the recording option strips the rest.
const DATALESS_WARNINGS: &[&str] = &["RUN_PAUSED_COST_CAP"];

impl TraceEntry {
    /// The entry as expression.ts's `MovementTraceEntry` object.
    pub fn to_js(&self) -> Js {
        let kind = |k: &str| ("kind", Js::str(k));
        match self {
            TraceEntry::Warning { code, message } => {
                let mut members = vec![kind("warning"), ("code", Js::str(code.clone()))];
                if let Some(message) = message {
                    members.push(("message", Js::str(message.clone())));
                }
                env::object_of(members)
            }
            TraceEntry::Gate { outcome, reads } => {
                let mut members = vec![kind("gate"), ("outcome", Js::Bool(*outcome))];
                if let Some(reads) = reads {
                    members.push(("reads", recorded_by_name(reads)));
                }
                env::object_of(members)
            }
            TraceEntry::FieldMiss { binding, field, available } => {
                let mut members = vec![kind("field_miss"), ("binding", Js::str(binding.clone())), ("field", Js::str(field.clone()))];
                if let Some(available) = available {
                    members.push(("available", Js::array(available.iter().map(|k| Js::str(k.clone())).collect())));
                }
                env::object_of(members)
            }
            TraceEntry::Block { root, positions, recorded, landed, pages } => {
                let mut members = vec![kind("block"), ("root", Js::str(root.clone())), ("positions", Js::Number(*positions as f64))];
                if let Some(recorded) = recorded {
                    members.push(("recorded", Js::Number(*recorded as f64)));
                }
                if let Some(landed) = landed {
                    members.push(("landed", Js::array(landed.iter().map(RecordedValue::to_js).collect())));
                }
                if let Some(pages) = pages {
                    members.push(("pages", Js::Number(*pages as f64)));
                }
                env::object_of(members)
            }
            TraceEntry::Members { root, positions, recorded } => env::object_of(vec![
                kind("block"),
                ("root", Js::str(*root)),
                ("positions", Js::Number(*positions as f64)),
                ("recorded", Js::Number(*recorded as f64)),
            ]),
            TraceEntry::Extraction(members) | TraceEntry::Plugin(members) | TraceEntry::Read(members) | TraceEntry::Chunks(members) | TraceEntry::Random(members) => {
                let name = match self {
                    TraceEntry::Extraction(_) => "extraction",
                    TraceEntry::Plugin(_) => "plugin",
                    TraceEntry::Chunks(_) => "chunks",
                    TraceEntry::Random(_) => "random",
                    _ => "read",
                };
                let mut object = js::JsObject::new();
                object.set("kind".into(), Js::str(name));
                for (key, value) in &members.0 {
                    object.set(key.clone(), value.clone());
                }
                Js::object(object)
            }
            TraceEntry::Recording { level, files } => env::object_of(vec![
                kind("recording"),
                ("traceVersion", Js::Number(f64::from(TRACE_VERSION))),
                ("level", Js::str(level.word())),
                ("files", Js::array(files.iter().map(|(file, path)| env::object_of(vec![("file", Js::str(&**file)), ("path", path.as_deref().map_or(Js::Null, Js::str))])).collect())),
            ]),
            TraceEntry::Statement => env::object_of(vec![kind("statement")]),
            TraceEntry::Assign { name, value } => {
                let mut members = vec![kind("assign"), ("name", Js::str(name.clone()))];
                if let Some(value) = value {
                    members.push(("value", value.to_js()));
                }
                env::object_of(members)
            }
            TraceEntry::Call { callee, frame, args } => {
                let mut members = vec![kind("call"), ("callee", Js::str(callee.clone())), ("frame", Js::str(frame.clone()))];
                if let Some(args) = args {
                    members.push(("args", recorded_by_name(args)));
                }
                env::object_of(members)
            }
            TraceEntry::Return { callee, frame, value } => {
                let mut members = vec![kind("return"), ("callee", Js::str(callee.clone())), ("frame", Js::str(frame.clone()))];
                if let Some(value) = value {
                    members.push(("value", value.to_js()));
                }
                env::object_of(members)
            }
            TraceEntry::Write { outcome, refused, index, into, modes, values, error } => {
                let mut members = vec![kind("write"), ("outcome", Js::str(outcome.word()))];
                if let Some(refused) = refused {
                    members.push(("refused", Js::str(refused.clone())));
                }
                if let Some(index) = index {
                    members.push(("writeIndex", Js::Number(*index as f64)));
                }
                if let Some(WrittenInto { name, path }) = into {
                    let path = Js::array(path.iter().map(|edge| Js::str(edge.clone())).collect());
                    members.push(("into", env::object_of(vec![("name", Js::str(name.clone())), ("path", path)])));
                }
                if !modes.is_empty() {
                    let mut by_field = js::JsObject::new();
                    for (field, mode) in modes {
                        by_field.set(field.clone(), Js::str(mode_word(*mode)));
                    }
                    members.push(("modes", Js::object(by_field)));
                }
                if let Some(values) = values {
                    members.push(("values", values.to_js()));
                }
                if let Some(error) = error {
                    members.push(("error", error.to_js()));
                }
                env::object_of(members)
            }
            TraceEntry::Fired { function, run, arguments } => {
                let mut members = vec![kind("fired"), ("function", Js::str(function.clone()))];
                if let Some(run) = run {
                    members.push(("run", Js::str(run.clone())));
                }
                if let Some(arguments) = arguments {
                    members.push(("arguments", Js::array(arguments.iter().map(RecordedValue::to_js).collect())));
                }
                env::object_of(members)
            }
            TraceEntry::Failure { code, message } => {
                let mut members = vec![kind("failure"), ("code", Js::str(code.clone()))];
                if let Some(message) = message {
                    members.push(("message", message.to_js()));
                }
                env::object_of(members)
            }
            TraceEntry::Parked => env::object_of(vec![kind("parked")]),
            TraceEntry::ValuesLeftOut { steps } => env::object_of(vec![kind("values_left_out"), ("steps", Js::Number(*steps as f64))]),
        }
    }

    /// A kind a host that set no recording option already reads: one the
    /// trace carried before recording, and so one whose landing asks for a
    /// hand-over.
    pub fn predates_recording(&self) -> bool {
        match self {
            TraceEntry::Warning { .. }
            | TraceEntry::Gate { .. }
            | TraceEntry::FieldMiss { .. }
            | TraceEntry::Block { .. }
            | TraceEntry::Extraction(_)
            | TraceEntry::Plugin(_)
            | TraceEntry::Read(_)
            | TraceEntry::Chunks(_) => true,
            TraceEntry::Recording { .. }
            | TraceEntry::Statement
            | TraceEntry::Members { .. }
            | TraceEntry::Assign { .. }
            | TraceEntry::Call { .. }
            | TraceEntry::Return { .. }
            | TraceEntry::Write { .. }
            | TraceEntry::Fired { .. }
            | TraceEntry::Failure { .. }
            | TraceEntry::Parked
            | TraceEntry::ValuesLeftOut { .. }
            // New in the release that draws: it goes with the next hand-over,
            // so a host is asked no more often than before.
            | TraceEntry::Random(_) => false,
        }
    }

    /// The entry without the members that carry the event's or a connected
    /// system's data (a prompt, a payload's keys, extracted entities, file
    /// names, a plugin's or a failure's texts): what a recording below the
    /// values level keeps. Outcomes, counts, timings, kinds and model names
    /// stay.
    pub fn without_data(self) -> TraceEntry {
        match self {
            TraceEntry::Warning { code, message } => {
                let message = message.filter(|_| DATALESS_WARNINGS.contains(&code.as_str()));
                TraceEntry::Warning { code, message }
            }
            TraceEntry::FieldMiss { binding, field, .. } => TraceEntry::FieldMiss { binding, field, available: None },
            TraceEntry::Extraction(members) => TraceEntry::Extraction(members.without(&["files", "reply", "retried", "entities", "coerced"])),
            TraceEntry::Read(members) => TraceEntry::Read(members.without(&["name", "contentType", "detail"])),
            TraceEntry::Plugin(members) => TraceEntry::Plugin(members.without(&["url", "fields", "outcome"])),
            // Recording's own kinds carry values only at `values`.
            entry @ (TraceEntry::Gate { .. }
            | TraceEntry::Block { .. }
            | TraceEntry::Members { .. }
            | TraceEntry::Chunks(_)
            | TraceEntry::Random(_)
            | TraceEntry::Recording { .. }
            | TraceEntry::Statement
            | TraceEntry::Assign { .. }
            | TraceEntry::Call { .. }
            | TraceEntry::Return { .. }
            | TraceEntry::Write { .. }
            | TraceEntry::Fired { .. }
            | TraceEntry::Failure { .. }
            | TraceEntry::Parked
            | TraceEntry::ValuesLeftOut { .. }) => entry,
        }
    }
}

/// When the run's trace reaches its host (docs/contracts/run-trace.md, "The
/// hand-over"): the run's input's `traceHandOver` and
/// `maxHeldTraceEntries`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandOver {
    /// What a statement would have handed over is kept, and handed over in
    /// one `trace.append` just before the engine's next other request, as
    /// the segment ends, or once `most` entries are kept.
    Held { most: usize },
    /// After each statement that traced one of the kinds every host reads:
    /// for a host that shows the trace while the run goes.
    EachStatement,
}

/// The most entries held when the host names no number.
pub const DEFAULT_MOST_HELD: usize = 256;

impl HandOver {
    /// The hand-over the run's input asks for, or the name of its refusal.
    pub fn asked(hand_over: Option<&str>, most: usize) -> Result<HandOver, &'static str> {
        if most == 0 {
            return Err("max_held_trace_entries_zero");
        }
        match hand_over {
            None | Some("held") => Ok(HandOver::Held { most }),
            Some("eachStatement") => Ok(HandOver::EachStatement),
            Some(_) => Err("trace_hand_over_unknown"),
        }
    }
}

/// One flow's trace entries not yet handed to the host, in the order they
/// landed.
///
/// Only an entry of a kind that predates recording makes the buffer urgent:
/// a statement whose entries are all recording's own asks for no hand-over,
/// so a host sees as many `trace.append`s as it did before it asked to
/// record; those entries go with the next urgent hand-over, or as the
/// segment closes.
#[derive(Debug, Default)]
pub struct FlowTrace {
    pending: RefCell<Vec<Traced>>,
    urgent: Cell<bool>,
}

impl FlowTrace {
    pub fn push(&self, entry: Traced) {
        if entry.entry.predates_recording() {
            self.urgent.set(true);
        }
        self.pending.borrow_mut().push(entry);
    }

    /// Several entries, after those already waiting: a joined flow's.
    pub fn extend(&self, entries: Vec<Traced>) {
        if entries.iter().any(|traced| traced.entry.predates_recording()) {
            self.urgent.set(true);
        }
        self.pending.borrow_mut().extend(entries);
    }

    /// The buffer and its urgency exchanged for `other`'s: the running
    /// flow's for another's (crate::flow).
    pub fn swap(&self, other: &mut Vec<Traced>, urgent: &mut bool) {
        std::mem::swap(&mut *self.pending.borrow_mut(), other);
        *urgent = self.urgent.replace(*urgent);
    }

    /// Whether an entry of a kind every host reads waits.
    pub fn urgent(&self) -> bool {
        self.urgent.get()
    }

    /// Everything buffered, emptying the buffer: the next `trace.append`'s
    /// entries, or a joined flow's for its parent to splice.
    pub fn take(&self) -> Vec<Traced> {
        self.urgent.set(false);
        std::mem::take(&mut *self.pending.borrow_mut())
    }

    /// How many entries wait: where a statement's own entries will start.
    pub fn len(&self) -> usize {
        self.pending.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.borrow().is_empty()
    }

    /// The entries from `from` on, to finish one in place once the statement
    /// that wrote them knows the rest (an extraction's emitted entities).
    pub fn amend(&self, from: usize, amend: impl FnOnce(&mut [Traced])) {
        let mut pending = self.pending.borrow_mut();
        let from = from.min(pending.len());
        amend(&mut pending[from..]);
    }
}
