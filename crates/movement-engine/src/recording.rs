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

use std::cell::Cell;
use std::rc::Rc;

use movement_parser::ast::Loc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::address::Address;
use crate::env;
use crate::js::{Js, JsObject};
use crate::program::{Checked, DeclaringFile};
use crate::trace::TraceEntry;

/// The run-trace contract's version (docs/contracts/run-trace.md), which a
/// recorded segment's opening entry carries.
pub const TRACE_VERSION: u32 = 1;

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
}

/// A trace entry with the statement it came from, where the recording
/// option asks for one.
#[derive(Debug, Clone)]
pub struct Traced {
    pub entry: TraceEntry,
    pub address: Option<String>,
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
            object.set("address".into(), Js::str(address.clone()));
        }
        if let Some(place) = &self.place {
            object.set("place".into(), place.to_js());
        }
        Js::object(object)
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
}

impl Recorder {
    pub fn new(recording: Option<Recording>, checked: &Checked, carried_value_bytes: usize) -> Recorder {
        let mut files = vec![(DeclaringFile::Root, checked.root.hash.clone())];
        files.extend(checked.files.iter().map(|(path, (file, _))| (DeclaringFile::Library(path.clone()), file.hash.clone())));
        Recorder { recording, files, spent: Cell::new(carried_value_bytes) }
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

    /// Whether the kinds recording adds are traced at all.
    pub fn adds_kinds(&self) -> bool {
        self.level().is_some_and(|level| level >= Level::Places)
    }

    /// Whether today's entries lose their data members: below `values`.
    pub fn strips(&self) -> bool {
        matches!(self.level(), Some(Level::None | Level::Places))
    }

    /// Where `at` is in `file`, at `places` and `values`.
    pub fn place(&self, file: &DeclaringFile, at: Loc) -> Option<Place> {
        if !self.adds_kinds() {
            return None;
        }
        let (_, hash) = self.files.iter().find(|(declared, _)| declared == file)?;
        Some(Place { file: hash.clone(), line: at.line, col: at.col })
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_file_is_named_by_the_sha256_of_its_text() {
        assert_eq!(file_hash("x = 1\n"), "sha256:9e26bf369911c45c243c684147b23fc9e1dcfcf257d299a1c632016a6fcd33f4");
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
}
