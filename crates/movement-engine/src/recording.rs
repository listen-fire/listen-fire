//! Step recording (docs/contracts/run-trace.md): what a host asks the trace
//! to carry beyond today's, and the run's account of it.
//!
//! A host passes a recording option on every segment's input, or none. With
//! none the trace is exactly what it was before recording existed: hosts in
//! other repositories refuse kinds they do not know, so a new kind appears
//! only when a host asks. At `none` the trace keeps today's kinds without
//! the members that carry the event's or a connected system's data; at
//! `places` each entry also names its statement's address and its file and
//! line, and the kinds a debugger steps through join it; at `values` those
//! carry what each step set or saw, capped, and today's members are kept.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use movement_parser::ast::Loc;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

use crate::address::Address;
use crate::bindings::Binding;
use crate::env;
use crate::js::{Js, JsObject};
use crate::program::{Checked, DeclaringFile};
use crate::trace::TraceEntry;

/// The run-trace contract's version (docs/contracts/run-trace.md), which a
/// recorded segment's opening entry carries.
pub const TRACE_VERSION: u32 = 2;

/// What a host asks the trace to record, and the caps on what it keeps.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Recording {
    pub level: Level,
    /// A text longer than this, in UTF-16 units, is cut back to it.
    #[serde(default = "default_text_chars")]
    pub max_text_chars: usize,
    /// A list keeps this many of its first items.
    #[serde(default = "default_list_items")]
    pub max_list_items: usize,
    /// A fan-out body records this many of its first iterations.
    #[serde(default = "default_iterations")]
    pub max_iterations: usize,
    /// The run's recorded values stop at this many bytes of their JSON.
    #[serde(default = "default_value_bytes")]
    pub max_value_bytes: usize,
}

fn default_text_chars() -> usize {
    2_000
}

fn default_list_items() -> usize {
    20
}

fn default_iterations() -> usize {
    20
}

fn default_value_bytes() -> usize {
    262_144
}

impl Recording {
    pub fn at(level: Level) -> Recording {
        Recording { level, max_text_chars: default_text_chars(), max_list_items: default_list_items(), max_iterations: default_iterations(), max_value_bytes: default_value_bytes() }
    }

    pub fn none() -> Recording {
        Recording::at(Level::None)
    }

    pub fn places() -> Recording {
        Recording::at(Level::Places)
    }

    pub fn values() -> Recording {
        Recording::at(Level::Values)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Today's kinds, stripped of their data.
    None,
    /// Each step's place, and the kinds a debugger steps through.
    Places,
    /// What each step set or saw too.
    Values,
}

impl Level {
    pub fn word(self) -> &'static str {
        match self {
            Level::None => "none",
            Level::Places => "places",
            Level::Values => "values",
        }
    }
}

/// Where a statement is written: its file (by its text's hash) and the start
/// of its span, 1-based.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub file: Rc<str>,
    pub line: usize,
    pub col: usize,
}

impl Place {
    fn to_js(&self) -> Js {
        env::object_of(vec![("file", Js::str(&*self.file)), ("line", Js::Number(self.line as f64)), ("col", Js::Number(self.col as f64))])
    }

    /// `to_js` as the wire writes it.
    fn wire(&self) -> Json {
        env::wire_map([("file", env::wire_text(&self.file)), ("line", json!(self.line as f64)), ("col", json!(self.col as f64))])
    }
}

/// A trace entry with the statement it came from, where the recording
/// option asks for one.
#[derive(Debug, Clone)]
pub struct Traced {
    pub entry: TraceEntry,
    pub address: Option<Rc<str>>,
    pub place: Option<Place>,
}

impl Traced {
    /// The entry's members, then its address and place.
    pub fn to_js(&self) -> Js {
        let entry = self.entry.to_js();
        if self.address.is_none() && self.place.is_none() {
            return entry;
        }
        let mut object = match &entry {
            Js::Object(object) => JsObject::clone_of(object),
            _ => JsObject::new(),
        };
        if let Some(address) = &self.address {
            object.set("address".into(), Js::str(&**address));
        }
        if let Some(place) = &self.place {
            object.set("place".into(), place.to_js());
        }
        Js::object(object)
    }

    /// `to_js` as a `trace.append`'s list writes it, onto `list`. A gate, one
    /// a member wherever a list op's function holds an `if`, is written
    /// straight onto the wire; any other entry is built as its object first.
    pub(crate) fn write_onto(&self, list: &mut env::PlainList) {
        let TraceEntry::Gate { outcome, reads } = &self.entry else {
            let member = list.value(&self.to_js(), 1);
            list.push(member);
            return;
        };
        // Each member written where it goes: no list of pairs is built only
        // to be written out again.
        let mut members = Vec::with_capacity(2 + usize::from(reads.is_some()) + usize::from(self.address.is_some()) + usize::from(self.place.is_some()));
        members.push(env::wire_member("kind", env::wire_text("gate")));
        members.push(env::wire_member("outcome", Json::Bool(*outcome)));
        if let Some(reads) = reads {
            // The entry sits a level under the list, its reads two, each read three.
            let reads = reads.iter().map(|(name, read)| env::wire_member(name, read.wire(list, 3))).collect();
            members.push(env::wire_member("reads", env::wire_map_of(reads)));
        }
        if let Some(address) = &self.address {
            members.push(env::wire_member("address", env::wire_text(address)));
        }
        if let Some(place) = &self.place {
            members.push(env::wire_member("place", place.wire()));
        }
        list.push(env::wire_map_of(members));
    }
}

/// A file's name on the trace: `sha256:` and the lowercase hex SHA-256 of
/// its text's UTF-8 bytes as a reader outside reads them, as
/// `park.sources.save` names a library's text.
pub fn file_hash(text: &str) -> String {
    let external = movement_parser::util::form::external_text(text);
    let digest = Sha256::digest(external.as_bytes());
    let mut name = String::with_capacity(7 + 64);
    name.push_str("sha256:");
    for byte in digest.iter() {
        name.push_str(&format!("{byte:02x}"));
    }
    name
}

/// The run's recording: the host's option (none: today's trace), the files
/// its places name, and the values it has spent.
pub struct Recorder {
    recording: Option<Recording>,
    /// The root first, then each linked library by path.
    files: Vec<(DeclaringFile, Rc<str>)>,
    /// Bytes of recorded values spent, this segment and the run's before it.
    spent: Cell<usize>,
    /// The steps this segment recorded without their values, the budget
    /// spent.
    left_out: Cell<usize>,
    /// The record the run's event is, once read (`knows_event`).
    event: RefCell<Option<Binding>>,
}

impl Recorder {
    pub fn new(recording: Option<Recording>, checked: &Checked, carried_value_bytes: usize) -> Recorder {
        let mut files = vec![(DeclaringFile::Root, checked.root.hash.clone())];
        files.extend(checked.files.iter().map(|(path, (file, _))| (DeclaringFile::Library(path.clone()), file.hash.clone())));
        Recorder { recording, files, spent: Cell::new(carried_value_bytes), left_out: Cell::new(0), event: RefCell::default() }
    }

    /// The level asked, `None` for a host that asked nothing.
    pub fn level(&self) -> Option<Level> {
        self.recording.as_ref().map(|recording| recording.level)
    }

    /// Whether an entry at `address` carries its place, and whether the
    /// kinds recording adds are traced there: at `places` and `values`,
    /// within the first iterations of every fan-out the address is inside.
    pub fn places(&self, address: &Address) -> bool {
        match &self.recording {
            Some(recording) if recording.level >= Level::Places => address.iterations().all(|index| index < recording.max_iterations),
            _ => false,
        }
    }

    /// Whether `address` is inside the first iterations of every fan-out it
    /// is in, the cap a host that asked nothing has the default of.
    pub fn within_iteration_cap(&self, address: &Address) -> bool {
        let cap = self.recording.as_ref().map_or_else(default_iterations, |recording| recording.max_iterations);
        address.iterations().all(|index| index < cap)
    }

    /// Whether the kinds recording adds are traced at all.
    pub fn adds_kinds(&self) -> bool {
        self.level().is_some_and(|level| level >= Level::Places)
    }

    /// How many of a fan-out's first iterations are recorded.
    pub fn max_iterations(&self) -> usize {
        self.recording.as_ref().map_or(usize::MAX, |recording| recording.max_iterations)
    }

    /// Whether entries carry recorded values: at `values`.
    pub fn adds_values(&self) -> bool {
        self.level() == Some(Level::Values)
    }

    /// Whether today's entries lose their data members: below `values`.
    pub fn strips(&self) -> bool {
        matches!(self.level(), Some(Level::None | Level::Places))
    }

    /// `file`'s name and, for a statement starting at `start`, its place:
    /// what a site keeps so that each entry it places cites them without
    /// finding the file again.
    pub(crate) fn written(&self, file: &DeclaringFile, start: Option<Loc>) -> crate::flow::Written {
        let file = self.file_name(file);
        let place = file.as_ref().zip(start).map(|(file, at)| Place { file: Rc::clone(file), line: at.line, col: at.col });
        crate::flow::Written { file, place }
    }

    /// The name `file`'s text goes by, at `places` and `values`: what a
    /// `place` and a literal's provenance cite.
    pub fn file_name(&self, file: &DeclaringFile) -> Option<Rc<str>> {
        if !self.adds_kinds() {
            return None;
        }
        self.files.iter().find(|(declared, _)| declared == file).map(|(_, hash)| hash.clone())
    }

    /// `file_name` as the file's number among the run's files, which never
    /// change in a run: what a literal's origin keeps until something reads it.
    pub(crate) fn file_number(&self, file: &DeclaringFile) -> Option<u32> {
        if !self.adds_kinds() {
            return None;
        }
        self.files.iter().position(|(declared, _)| declared == file).map(|number| number as u32)
    }

    /// The name of the file `file_number` gave.
    pub(crate) fn numbered_file_name(&self, number: u32) -> Option<Rc<str>> {
        self.files.get(number as usize).map(|(_, hash)| hash.clone())
    }

    /// The segment's opening entry, at `places` and `values`.
    pub fn header(&self) -> Option<TraceEntry> {
        let level = self.level().filter(|level| *level >= Level::Places)?;
        let files = self
            .files
            .iter()
            .map(|(declared, hash)| {
                let path = match declared {
                    DeclaringFile::Root => None,
                    DeclaringFile::Library(path) => Some(path.clone()),
                };
                (hash.clone(), path)
            })
            .collect();
        Some(TraceEntry::Recording { level, files })
    }

    /// Bytes of recorded values the run has spent.
    pub fn value_bytes(&self) -> usize {
        self.spent.get()
    }

    /// One entry's values, admitted whole or not at all against the run's
    /// budget: each spends the UTF-8 length of its value's JSON text. A
    /// refusal counts one step left out.
    pub fn admit(&self, values: &[&RecordedValue]) -> bool {
        let Some(recording) = self.values() else { return false };
        let cost: usize = values.iter().map(|recorded| env::json_text_len(&recorded.value)).sum();
        if self.spent.get() + cost > recording.max_value_bytes {
            self.left_out.set(self.left_out.get() + 1);
            return false;
        }
        self.spent.set(self.spent.get() + cost);
        true
    }

    /// `value`, where the budget admits it.
    pub fn admitted(&self, value: Option<RecordedValue>) -> Option<RecordedValue> {
        value.filter(|value| self.admit(&[value]))
    }

    /// The segment's closing entry, when it left any step's values out; the
    /// count starts again after it.
    pub fn closing(&self) -> Option<TraceEntry> {
        let steps = self.left_out.replace(0);
        (steps > 0).then_some(TraceEntry::ValuesLeftOut { steps })
    }

    /// The caps, at `values`: below it no value is built.
    fn values(&self) -> Option<&Recording> {
        self.recording.as_ref().filter(|recording| recording.level == Level::Values)
    }

    /// What `binding` holds, recorded: at `values` only. A binding with no
    /// plain form (a function, a connection) is recorded as why not.
    pub fn value(&self, binding: &Binding) -> Option<RecordedValue> {
        let recording = self.values()?;
        Some(RecordedValue::of_plain(plain_of(binding, self.event.borrow().as_ref()), recording))
    }

    /// `value` recorded as it is: at `values` only.
    pub fn plain(&self, value: &Js) -> Option<RecordedValue> {
        let recording = self.values()?;
        Some(RecordedValue::of_plain(plain_data(value, self.event.borrow().as_ref()), recording))
    }

    /// The record the run's event is (its source position), which a binding
    /// of the event is recorded as: known once the run has read its event.
    pub fn knows_event(&self, record: Binding) {
        *self.event.borrow_mut() = Some(record);
    }

    /// The arguments a function was entered with, at `values`, where the
    /// budget admits them whole.
    pub fn args<N: AsRef<str>>(&self, args: &[(N, Binding)]) -> Option<Vec<(String, RecordedValue)>> {
        self.adds_values()
            .then(|| args.iter().filter_map(|(name, bound)| Some((name.as_ref().to_string(), self.value(bound)?))).collect::<Vec<_>>())
            .filter(|args| self.admit(&args.iter().map(|(_, value)| value).collect::<Vec<_>>()))
    }
}

/// Why a value has no plain form.
type WhyNot = std::borrow::Cow<'static, str>;

/// A binding read down to plain data, or why it has none.
fn plain_of(binding: &Binding, event: Option<&Binding>) -> Result<Js, WhyNot> {
    let held = match binding {
        Binding::Value(value) => value.value.clone(),
        Binding::Movement(_) | Binding::Closure(_) => return Err("a function".into()),
        Binding::Plugin(_) => return Err("a plugin".into()),
        Binding::Instance(_) | Binding::Opaque { .. } => return Err("a connection".into()),
        Binding::Shape(_) => return Err("a node declaration".into()),
        Binding::Event
        | Binding::Handle(_)
        | Binding::Node(_)
        | Binding::Landed(_)
        | Binding::Extracted { .. }
        | Binding::Positions(_)
        | Binding::Tuple(_)
        | Binding::ShapePosition(_)
        | Binding::Resource(_) => crate::record::held(binding.clone()),
    };
    plain_data(&held, event)
}

const NOT_PLAIN: &str = "not plain data";

/// `value` read down to plain data: each record in it whole (its fields and
/// its edges' landings), or, where a record has no whole plain form (it
/// reaches itself, a field and an edge share a name, its system holds its
/// fields), its own fields (`own_fields`), its edges left out. The event
/// is recorded as the record it is (`event`).
fn plain_data(value: &Js, event: Option<&Binding>) -> Result<Js, WhyNot> {
    if let Ok(plain) = crate::record::plain_value_of(value) {
        return Ok(plain);
    }
    if crate::js::holds_itself(value) {
        return Err(NOT_PLAIN.into());
    }
    fields_within(value, event, &mut Vec::new())
}

/// `plain_data` below the top: `path` holds the records whose fields are
/// being read, so one a field holds again is refused rather than followed.
fn fields_within(value: &Js, event: Option<&Binding>, path: &mut Vec<Binding>) -> Result<Js, WhyNot> {
    crate::deep::walking(|| match crate::record::binding_of(value) {
        Some(record) => crate::record::plain_value_of(value).or_else(|_| own_fields(&record, event, path)),
        None => match value {
            Js::Array(list) => Ok(Js::array(list.items().iter().map(|item| fields_within(item, event, path)).collect::<Result<_, _>>()?)),
            Js::Object(dict) => {
                let mut plain = JsObject::new();
                for (key, item) in dict.entries() {
                    plain.set(key.clone(), fields_within(item, event, path)?);
                }
                Ok(Js::object(plain))
            }
            other => Ok(other.clone()),
        },
    })
}

/// A record's own fields as plain data: for a system's record, the fields
/// its type declares, from the data its system answered with it (never a
/// key the program cannot read); every other record's dot plane. A system's
/// record whose stamp is a name two types show is recorded with the stamp
/// function's message, and the run goes on: a recording only observes, and
/// a run must end as it ends at every recording level.
fn own_fields(record: &Binding, event: Option<&Binding>, path: &mut Vec<Binding>) -> Result<Js, WhyNot> {
    if path.iter().any(|seen| seen.is(record)) {
        return Err(NOT_PLAIN.into());
    }
    path.push(record.clone());
    let fields = match record {
        Binding::Event => match event {
            Some(record @ Binding::Landed(_)) => own_fields(record, None, path),
            _ => Err(NOT_PLAIN.into()),
        },
        Binding::Landed(landed) => match crate::traverse::declared_fields(landed) {
            Ok(Some(fields)) => fields_within(&fields, event, path),
            Ok(None) => Err(NOT_PLAIN.into()),
            Err(failure) => Err(crate::run::failure_parts(&failure).1.into()),
        },
        Binding::Positions(records) => {
            records.iter().map(|record| fields_within(&crate::record::held(record.clone()), event, path)).collect::<Result<_, _>>().map(Js::array)
        }
        Binding::Value(value) => fields_within(&value.value, event, path),
        other => match crate::record::fields_of(other) {
            Ok(fields) => fields_within(&Js::object(fields), event, path),
            Err(_) => Err(NOT_PLAIN.into()),
        },
    };
    path.pop();
    fields
}

/// A value a step set or saw, capped: what was cut is stated beside it,
/// never marked inside it, where the run's own data could spell the mark.
#[derive(Debug, Clone)]
pub struct RecordedValue {
    pub value: Js,
    /// Each cut, in the order a walk of the value meets it.
    pub cuts: Vec<Cut>,
    /// Why the value is not recorded (`value` is then null).
    pub unrecorded: Option<String>,
}

/// Where a value was cut (an RFC 6901 pointer into it) and how long the
/// text or list there was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cut {
    Text { at: String, chars: usize },
    List { at: String, items: usize },
}

impl RecordedValue {
    /// `value` (plain data) under the caps: a text longer than its cap cut
    /// back to a whole character at or under it, a list to its first items.
    pub fn of(value: &Js, recording: &Recording) -> RecordedValue {
        let mut cuts = Vec::new();
        let value = capped(value, recording, &mut String::new(), &mut cuts);
        RecordedValue { value, cuts, unrecorded: None }
    }

    /// A value read down to plain data, capped, or why it has none.
    fn of_plain(plain: Result<Js, WhyNot>, recording: &Recording) -> RecordedValue {
        match plain {
            Ok(plain) => RecordedValue::of(&plain, recording),
            Err(why) => RecordedValue::unrecorded(&why),
        }
    }

    pub fn unrecorded(why: &str) -> RecordedValue {
        RecordedValue { value: Js::Null, cuts: Vec::new(), unrecorded: Some(why.to_string()) }
    }

    /// `{value, cuts?, unrecorded?}`.
    pub fn to_js(&self) -> Js {
        let mut members = vec![("value", self.value.clone())];
        if let Some(cuts) = self.cuts_js() {
            members.push(("cuts", cuts));
        }
        if let Some(why) = &self.unrecorded {
            members.push(("unrecorded", Js::str(why.clone())));
        }
        env::object_of(members)
    }

    fn cuts_js(&self) -> Option<Js> {
        if self.cuts.is_empty() {
            return None;
        }
        let cuts = self
            .cuts
            .iter()
            .map(|cut| match cut {
                Cut::Text { at, chars } => env::object_of(vec![("at", Js::str(at.clone())), ("chars", Js::Number(*chars as f64))]),
                Cut::List { at, items } => env::object_of(vec![("at", Js::str(at.clone())), ("items", Js::Number(*items as f64))]),
            })
            .collect();
        Some(Js::array(cuts))
    }

    /// `to_js` as the wire writes it `depth` levels under `list`: the value
    /// itself is written as it stands, never copied into an object first.
    fn wire(&self, list: &mut env::PlainList, depth: usize) -> Json {
        let mut members = Vec::with_capacity(3);
        // A member holding `undefined` is left out, as the encoder leaves it out.
        if !matches!(self.value, Js::Undefined) {
            members.push(("value", list.value(&self.value, depth + 1)));
        }
        if let Some(cuts) = self.cuts_js() {
            members.push(("cuts", list.value(&cuts, depth + 1)));
        }
        if let Some(why) = &self.unrecorded {
            members.push(("unrecorded", env::wire_text(why)));
        }
        env::wire_map(members)
    }
}

/// The value with its texts and lists cut, each cut noted at `at`.
fn capped(value: &Js, recording: &Recording, at: &mut String, cuts: &mut Vec<Cut>) -> Js {
    crate::deep::walking(|| match value {
        Js::String(text) => {
            let text = text.as_str();
            let units: usize = text.chars().map(char::len_utf16).sum();
            if units <= recording.max_text_chars {
                return value.clone();
            }
            let mut kept = 0;
            let mut end = 0;
            for (index, c) in text.char_indices() {
                if kept + c.len_utf16() > recording.max_text_chars {
                    break;
                }
                kept += c.len_utf16();
                end = index + c.len_utf8();
            }
            cuts.push(Cut::Text { at: at.clone(), chars: units });
            Js::str(&text[..end])
        }
        Js::Array(list) => {
            let items = list.items();
            if items.len() > recording.max_list_items {
                cuts.push(Cut::List { at: at.clone(), items: items.len() });
            }
            let kept = items
                .iter()
                .take(recording.max_list_items)
                .enumerate()
                .map(|(index, item)| {
                    let length = at.len();
                    at.push('/');
                    at.push_str(&index.to_string());
                    let item = capped(item, recording, at, cuts);
                    at.truncate(length);
                    item
                })
                .collect();
            Js::array(kept)
        }
        Js::Object(object) => {
            let mut kept = JsObject::new();
            for (key, item) in object.entries() {
                let length = at.len();
                at.push('/');
                at.push_str(&key.replace('~', "~0").replace('/', "~1"));
                kept.set(key.clone(), capped(item, recording, at, cuts));
                at.truncate(length);
            }
            Js::object(kept)
        }
        other => other.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value as Json, json};

    #[test]
    fn a_file_is_named_by_the_sha256_of_its_text() {
        assert_eq!(file_hash("x = 1\n"), "sha256:9e26bf369911c45c243c684147b23fc9e1dcfcf257d299a1c632016a6fcd33f4");
    }

    fn recorded(value: Json, recording: Recording) -> Json {
        let value = env::js_of_json(&value);
        env::json_of_js(&RecordedValue::of(&value, &recording).to_js())
    }

    #[test]
    fn a_long_text_is_cut_at_its_cap_with_its_length_noted() {
        let recording = Recording { max_text_chars: 5, ..Recording::values() };
        assert_eq!(recorded(json!("abcdefghij"), recording), json!({"value": "abcde", "cuts": [{"at": "", "chars": 10}]}));
    }

    #[test]
    fn a_cut_never_splits_a_surrogate_pair() {
        let recording = Recording { max_text_chars: 3, ..Recording::values() };
        assert_eq!(recorded(json!("ab😀c"), recording), json!({"value": "ab", "cuts": [{"at": "", "chars": 5}]}));
    }

    #[test]
    fn a_long_list_keeps_its_first_items_and_its_count_at_any_depth() {
        let recording = Recording { max_list_items: 2, ..Recording::values() };
        assert_eq!(recorded(json!({"rows": [0, 1, 2, 3, 4]}), recording), json!({"value": {"rows": [0, 1]}, "cuts": [{"at": "/rows", "items": 5}]}));
    }

    #[test]
    fn the_option_reads_its_three_levels_and_refuses_another() {
        let values: Recording = serde_json::from_value(json!({"level": "values"})).unwrap();
        assert_eq!(values, Recording::values());
        assert_eq!((values.max_text_chars, values.max_list_items, values.max_iterations, values.max_value_bytes), (2_000, 20, 20, 262_144));
        let none: Recording = serde_json::from_value(json!({"level": "none"})).unwrap();
        assert_eq!(none, Recording::none());
        for refused in [json!({}), json!({"level": "all"}), json!({"level": "none", "extra": 1})] {
            assert!(serde_json::from_value::<Recording>(refused.clone()).is_err(), "{refused}");
        }
    }

    fn node(fields: Json, edges: Vec<(&str, Vec<Binding>)>) -> Binding {
        let Js::Object(fields) = env::js_of_json(&fields) else { panic!("fields are a map") };
        let field_order = fields.entries().iter().map(|(key, _)| key.clone()).collect();
        let edges = edges.into_iter().map(|(name, landings)| (name.to_string(), crate::bindings::Edge::landed(landings))).collect();
        Binding::Node(Rc::new(std::cell::RefCell::new(crate::bindings::Node { fields: JsObject::clone_of(&fields), field_order, edges, ..Default::default() })))
    }

    fn plain(binding: &Binding) -> Result<Json, WhyNot> {
        plain_of(binding, None).map(|plain| env::json_of_js(&plain))
    }

    #[test]
    fn a_record_whose_field_and_edge_share_a_name_is_recorded_as_its_fields() {
        let clashing = node(json!({"Title": "Cave", "Lair": "deep"}), vec![("Lair", vec![node(json!({"Title": "inner"}), vec![])])]);
        assert_eq!(plain(&clashing), Ok(json!({"Title": "Cave", "Lair": "deep"})));
    }

    #[test]
    fn a_record_that_reaches_itself_is_recorded_as_its_fields() {
        let looped = node(json!({"Title": "Cave"}), vec![]);
        let Binding::Node(held) = &looped else { unreachable!() };
        held.borrow_mut().edges.push(("Back".into(), crate::bindings::Edge::landed(vec![looped.clone()])));
        assert_eq!(plain(&looped), Ok(json!({"Title": "Cave"})));
        // A list holding it records each record so, and a plain record whole.
        let whole = node(json!({"Title": "Lake"}), vec![("Fish", vec![node(json!({"Name": "pike"}), vec![])])]);
        let list = Binding::Value(env::ValueBinding { value: Js::array(vec![crate::record::held(looped.clone()), crate::record::held(whole)]), trail: None, many: false });
        assert_eq!(plain(&list), Ok(json!([{"Title": "Cave"}, {"Title": "Lake", "Fish": [{"Name": "pike"}]}])));
        held.borrow_mut().edges.clear();
    }

    /// A record `crm` answered at `position`, read through a schema of
    /// `positions`.
    fn landed(positions: Json, position: Json) -> Binding {
        let schema = serde_json::from_value(json!({"positions": positions, "collections": {}})).expect("a schema");
        let graph = Rc::new(crate::bindings::InstanceBinding { name: "crm".into(), adapter_slug: "crm".into(), credential_name: None, construction_config: Vec::new(), schema: Some(schema) });
        let instance = crate::host::Instance { id: "i".into(), methods: Rc::new(Vec::new()) };
        let read = crate::traverse::Read { instance, adapter_type: "crm".into(), graph, start_surface_type: None, incoming: false, edge_properties: false, streams: false, raw: false };
        Binding::Landed(Rc::new(crate::bindings::Landed::new(env::js_of_json(&position), None, Rc::new(read))))
    }

    fn position(record_type: &str, data: Json) -> Json {
        json!({"adapterType": "crm", "recordType": record_type, "identity": {"kind": "stable", "recordId": "r1", "data": data}})
    }

    #[test]
    fn a_system_record_is_recorded_as_the_fields_its_type_declares() {
        let positions = json!({
            "Charge": {"properties": {"Amount": "number", "Status": "text"}, "edges": {}, "fieldIds": {"Amount": "amt_1"}},
            "Raw": {"properties": {}, "edges": {}, "undescribed": true}
        });
        // Each declared field by its name, read at its id; a key the type
        // does not declare (an id, a token) is never recorded.
        let charge = position("Charge", json!({"amt_1": 5, "Amount": 999, "Status": "paid", "id": "ch_1", "token": "sk_live_x"}));
        assert_eq!(plain(&landed(positions.clone(), charge)), Ok(json!({"Amount": 5, "Status": "paid"})));
        // With no declared fields in hand, nothing is guessed.
        for unknown in [position("Raw", json!({"token": "sk_live_x"})), position("Other", json!({"Status": "paid"}))] {
            assert_eq!(plain(&landed(positions.clone(), unknown)), Err("not plain data".into()));
        }
    }
}
