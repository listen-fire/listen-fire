//! A build's transcript, and the two commands that read one.
//!
//! A transcript is a folder:
//!
//! - `transcript.jsonl`: one line per run of a program (`"line": "run"`:
//!   the addresses it was handed, what it spent and refused, what it differs
//!   from the straight run by), then one per segment of it (`"line":
//!   "segment"`): the state it woke from, what the host kept before it, the
//!   addresses it was handed, the hash of its output (its `done` and every
//!   request the host saw), and the hash of each state it saved.
//! - `states-<n>.jsonl`: `{sha, text}`, each saved state (and each store
//!   the host kept) once, in full, for the programs whose states are kept.
//! - `outputs-<n>.jsonl`: `{sha, text}`, each output once, in full, for
//!   the programs in the sample and for every run that differs from its
//!   straight run (and that straight run).
//! - `summary.json`: the counts and the time.
//!
//! No file passes `FILE_LIMIT`: a blob file is followed by the next number
//! before it would, and the writing stops with a message if the transcript
//! file would, or the folder would pass its limit.
//!
//! Two builds are compared line by line on the hashes, and where a hash
//! differs the full texts, when both are kept, show the first member that
//! differs. A state one build saved is woken by another from its full text.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value as Json, json};

use crate::corpus::Program;
use crate::host::{self, Kept, sha256};
use crate::pause::{self, Keep, Run, Wake};

pub const FILE_LIMIT: usize = 200 << 20;

/// A blob file is followed by the next before it passes this.
const BLOB_FILE: usize = 190 << 20;

/// Numbered files of `{sha, text}` lines.
struct Blobs {
    dir: PathBuf,
    stem: &'static str,
    number: usize,
    file: BufWriter<std::fs::File>,
    bytes: usize,
}

impl Blobs {
    fn create(dir: &Path, stem: &'static str) -> Blobs {
        Blobs { dir: dir.to_path_buf(), stem, number: 0, file: create(&dir.join(format!("{stem}-0.jsonl"))), bytes: 0 }
    }

    /// Writes one line; the bytes written.
    fn write(&mut self, sha: &str, text: &str) -> usize {
        let line = format!("{{\"sha\":\"{sha}\",\"text\":{}}}\n", serde_json::to_string(text).unwrap());
        assert!(line.len() <= BLOB_FILE, "a {} text of {} MB passes the file limit: stopped", self.stem, line.len() >> 20);
        if self.bytes + line.len() > BLOB_FILE {
            self.file.flush().expect("a blob file flushed");
            self.number += 1;
            self.file = create(&self.dir.join(format!("{}-{}.jsonl", self.stem, self.number)));
            self.bytes = 0;
        }
        self.file.write_all(line.as_bytes()).expect("a blob written");
        self.bytes += line.len();
        line.len()
    }
}

fn create(path: &Path) -> BufWriter<std::fs::File> {
    BufWriter::new(std::fs::File::create(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

pub struct Writer {
    transcript: BufWriter<std::fs::File>,
    transcript_bytes: usize,
    states: Blobs,
    outputs: Blobs,
    seen: BTreeSet<String>,
    /// Whether the program in hand keeps its states, and its outputs, in full.
    pub keep_states: bool,
    pub keep_outputs: bool,
    /// The most the folder may hold.
    limit: usize,
    pub bytes: usize,
}

impl Writer {
    pub fn create(dir: &Path, limit: usize) -> Writer {
        std::fs::create_dir_all(dir).expect("the transcript folder");
        for entry in std::fs::read_dir(dir).expect("the transcript folder reads").flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".jsonl") && (name.starts_with("states-") || name.starts_with("outputs-") || name == "transcript.jsonl") {
                std::fs::remove_file(entry.path()).expect("an old transcript file removed");
            }
        }
        Writer {
            transcript: create(&dir.join("transcript.jsonl")),
            transcript_bytes: 0,
            states: Blobs::create(dir, "states"),
            outputs: Blobs::create(dir, "outputs"),
            seen: BTreeSet::new(),
            keep_states: true,
            keep_outputs: false,
            limit,
            bytes: 0,
        }
    }

    fn count(&mut self, bytes: usize) {
        self.bytes += bytes;
        assert!(self.bytes <= self.limit, "the transcript folder would pass {} MB: stopped", self.limit >> 20);
    }

    fn line(&mut self, line: Json) {
        let line = format!("{line}\n");
        self.transcript_bytes += line.len();
        assert!(self.transcript_bytes <= FILE_LIMIT, "transcript.jsonl would pass {} MB: stopped", FILE_LIMIT >> 20);
        self.transcript.write_all(line.as_bytes()).expect("a transcript line written");
        self.count(line.len());
    }

    pub fn run(&mut self, program: &Program, name: &str, run: &Run, differences: &[String]) {
        let spent: Vec<&String> = run.segments.iter().flat_map(|s| &s.spent).collect();
        self.line(json!({
            "line": "run", "program": program.name, "run": name, "handed": run.handed, "spent": spent,
            "refused": run.refused, "cutShort": run.cut_short, "segments": run.segments.len(), "differences": differences,
        }));
        let index: BTreeMap<&String, usize> = run.handed.iter().enumerate().map(|(i, a)| (a, i)).collect();
        for segment in &run.segments {
            let parks: Vec<Json> = segment.parks.iter().map(|(method, address, sha)| json!([method, address, sha])).collect();
            let handed: Vec<usize> = segment.suspend_at.iter().map(|a| index[a]).collect();
            self.line(json!({
                "line": "segment", "program": program.name, "run": name, "label": segment.label, "resume": segment.resume, "reenter": segment.reenter,
                "spend": segment.spend, "kept": segment.kept, "suspendAt": bits(&handed, run.handed.len()), "out": segment.out, "parks": parks, "spent": segment.spent,
            }));
        }
    }

    pub fn finish(mut self, dir: &Path, summary: &Json) {
        self.transcript.flush().expect("the transcript flushed");
        self.states.file.flush().expect("the states flushed");
        self.outputs.file.flush().expect("the outputs flushed");
        std::fs::write(dir.join("summary.json"), serde_json::to_string_pretty(summary).unwrap()).expect("the summary written");
    }
}

impl Keep for Writer {
    fn state(&mut self, text: String) -> String {
        let sha = sha256(&text);
        if self.keep_states && self.seen.insert(sha.clone()) {
            let n = self.states.write(&sha, &text);
            self.count(n);
        }
        sha
    }

    fn output(&mut self, text: String) -> String {
        let sha = sha256(&text);
        if self.keep_outputs && self.seen.insert(sha.clone()) {
            let n = self.outputs.write(&sha, &text);
            self.count(n);
        }
        sha
    }
}

/// Which of `len` handed addresses a segment was handed, as hex, the first address the lowest bit.
fn bits(indexes: &[usize], len: usize) -> String {
    let mut nibbles = vec![0u8; len.div_ceil(4)];
    for &i in indexes {
        nibbles[i / 4] |= 1 << (i % 4);
    }
    nibbles.iter().map(|n| format!("{n:x}")).collect()
}

fn unbits(hex: &str, handed: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for (k, c) in hex.chars().enumerate() {
        let n = c.to_digit(16).expect("a hex digit");
        for b in 0..4 {
            if n & (1 << b) != 0 {
                out.push(handed[k * 4 + b].clone());
            }
        }
    }
    // A run hands its addresses sorted.
    out.sort();
    out
}

/// A transcript as read: its lines, and where each kept text lies on disk
/// (texts are read when asked for, never all held).
pub struct Transcript {
    pub lines: Vec<Json>,
    blobs: BTreeMap<String, (PathBuf, u64)>,
}

impl Transcript {
    pub fn read(dir: &Path) -> Transcript {
        let open = |path: &Path| std::io::BufReader::new(std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())));
        let lines = open(&dir.join("transcript.jsonl")).lines().map(|l| serde_json::from_str(&l.expect("a line")).expect("a JSON line")).collect();
        let mut blobs = BTreeMap::new();
        for entry in std::fs::read_dir(dir).expect("the transcript folder reads").flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !(name.ends_with(".jsonl") && (name.starts_with("states-") || name.starts_with("outputs-"))) {
                continue;
            }
            let mut reader = open(&entry.path());
            let (mut offset, mut line) = (0u64, String::new());
            while reader.read_line(&mut line).expect("a blob line") > 0 {
                let sha = line.get(8..72).expect("a blob line starts with its sha");
                blobs.insert(sha.to_string(), (entry.path(), offset));
                offset += line.len() as u64;
                line.clear();
            }
        }
        Transcript { lines, blobs }
    }

    fn text(&self, sha: &Json) -> Option<String> {
        let (path, offset) = self.blobs.get(sha.as_str()?)?;
        let mut file = std::fs::File::open(path).ok()?;
        file.seek(SeekFrom::Start(*offset)).ok()?;
        let mut line = String::new();
        std::io::BufReader::new(file).read_line(&mut line).ok()?;
        let blob: Json = serde_json::from_str(&line).ok()?;
        blob["text"].as_str().map(String::from)
    }
}

fn key(line: &Json) -> String {
    format!("{} | {} | {}", line["run"].as_str().unwrap_or_default(), line["line"].as_str().unwrap_or_default(), line["label"].as_str().unwrap_or_default())
}

/// The first member at which two JSON values part, as a pointer and both sides.
pub fn first_json_difference(a: &Json, b: &Json, at: &str) -> String {
    match (a, b) {
        (Json::Object(x), Json::Object(y)) => {
            let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for k in keys {
                if x.get(k) != y.get(k) {
                    return first_json_difference(x.get(k).unwrap_or(&Json::Null), y.get(k).unwrap_or(&Json::Null), &format!("{at}/{k}"));
                }
            }
            format!("{at}: equal")
        }
        (Json::Array(x), Json::Array(y)) => {
            for i in 0..x.len().max(y.len()) {
                if x.get(i) != y.get(i) {
                    return first_json_difference(x.get(i).unwrap_or(&Json::Null), y.get(i).unwrap_or(&Json::Null), &format!("{at}/{i}"));
                }
            }
            format!("{at}: equal")
        }
        _ => {
            let show = |v: &Json| v.to_string().chars().take(300).collect::<String>();
            format!("{at}: {} | {}", show(a), show(b))
        }
    }
}

fn parse(text: &str) -> Json {
    serde_json::from_str::<Json>(text).unwrap_or(Json::String(text.into()))
}

fn blob_difference(a: &Transcript, b: &Transcript, sha_a: &Json, sha_b: &Json) -> String {
    match (a.text(sha_a), b.text(sha_b)) {
        (Some(x), Some(y)) => first_json_difference(&parse(&x), &parse(&y), ""),
        _ => format!("{sha_a} | {sha_b} (no full text kept on both sides)"),
    }
}

/// Command 5: the first difference per program between two transcripts.
pub fn compare(a: &Path, b: &Path) -> Vec<String> {
    let (ta, tb) = (Transcript::read(a), Transcript::read(b));
    fn by_program(t: &Transcript) -> BTreeMap<String, Vec<&Json>> {
        let mut programs: BTreeMap<String, Vec<&Json>> = BTreeMap::new();
        for line in &t.lines {
            programs.entry(line["program"].as_str().unwrap_or_default().to_string()).or_default().push(line);
        }
        programs
    }
    let (pa, pb) = (by_program(&ta), by_program(&tb));
    let mut found = Vec::new();
    for name in pa.keys().chain(pb.keys()).collect::<BTreeSet<_>>() {
        let (Some(la), Some(lb)) = (pa.get(name), pb.get(name)) else {
            found.push(format!("{name}: only in {}", if pa.contains_key(name) { "the first" } else { "the second" }));
            continue;
        };
        let first = (0..la.len().max(lb.len())).find_map(|i| {
            let (x, y) = (la.get(i)?, lb.get(i)?);
            if x == y {
                return None;
            }
            if key(x) != key(y) {
                return Some(format!("line {i}: {} | {}", key(x), key(y)));
            }
            // Saved states first: they are kept in full, so their difference can be shown member by member.
            let member = ["parks", "resume", "kept", "out", "spend", "suspendAt", "spent", "handed", "refused", "differences", "segments"].into_iter().find(|m| x.get(*m) != y.get(*m)).unwrap_or("?");
            let detail = match member {
                "out" | "resume" | "kept" => blob_difference(&ta, &tb, &x[member], &y[member]),
                "parks" => {
                    let (xs, ys) = (x["parks"].as_array().cloned().unwrap_or_default(), y["parks"].as_array().cloned().unwrap_or_default());
                    match (0..xs.len().max(ys.len())).find(|&k| xs.get(k) != ys.get(k)) {
                        Some(k) => match (xs.get(k), ys.get(k)) {
                            (Some(p), Some(q)) if p[0] == q[0] && p[1] == q[1] => format!("park {k} ({} at {}): {}", p[0], p[1], blob_difference(&ta, &tb, &p[2], &q[2])),
                            (p, q) => format!("park {k}: {p:?} | {q:?}"),
                        },
                        None => "?".into(),
                    }
                }
                _ => first_json_difference(&x[member], &y[member], ""),
            };
            Some(format!("{}: `{member}` {detail}", key(x)))
        });
        let first = first.or_else(|| (la.len() != lb.len()).then(|| format!("{} lines | {} lines", la.len(), lb.len())));
        if let Some(first) = first {
            found.push(format!("{name}: {first}"));
        }
    }
    found
}

/// What a woken segment did, as a transcript records it.
fn recorded(driven: &host::Driven) -> (String, Vec<Json>) {
    let out = sha256(&json!({ "done": driven.done, "requests": driven.requests }).to_string());
    let parks = driven.parks.iter().map(|(method, args)| json!([method, args["address"], sha256(&args["state"].to_string())])).collect();
    (out, parks)
}

/// What a wake runs: the programs, and how each woken segment hands over its trace.
pub struct Waking<'a> {
    pub programs: &'a [Program],
    pub hand_over: crate::held::HandOver,
}

pub struct Woken {
    pub woken: usize,
    pub without_full_state: usize,
    pub differences: Vec<String>,
}

/// Command 6: each state the transcript at `from` saved, woken under this
/// build with what the writing build handed its wake, and its
/// continuation compared with what that build recorded. The first
/// difference per program.
pub fn wake(from: &Path, waking: &Waking) -> Woken {
    let t = Transcript::read(from);
    let by_name: BTreeMap<&str, &Program> = waking.programs.iter().map(|p| (p.name.as_str(), p)).collect();
    let mut handed: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    let mut woken = Woken { woken: 0, without_full_state: 0, differences: Vec::new() };
    let mut differed: BTreeSet<String> = BTreeSet::new();
    for line in &t.lines {
        let program = line["program"].as_str().unwrap_or_default().to_string();
        let run = line["run"].as_str().unwrap_or_default().to_string();
        if line["line"] == "run" {
            let list = line["handed"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
            handed.insert((program, run), list);
            continue;
        }
        if line["resume"].is_null() || differed.contains(&program) {
            continue;
        }
        let Some(source) = by_name.get(program.as_str()) else {
            woken.differences.push(format!("{program}: not in this build's corpus"));
            differed.insert(program);
            continue;
        };
        let Some(state) = t.text(&line["resume"]) else {
            woken.without_full_state += 1;
            continue;
        };
        let mut store = match line.get("kept").filter(|k| !k.is_null()) {
            Some(sha) => match t.text(sha) {
                Some(kept) => Kept::from_json(&serde_json::from_str(&kept).expect("a kept store"), source.cancel_after),
                None => {
                    woken.without_full_state += 1;
                    continue;
                }
            },
            None => Kept::new(source.cancel_after),
        };
        let suspend_at = unbits(line["suspendAt"].as_str().unwrap_or_default(), &handed[&(program.clone(), run.clone())]);
        let state: Json = serde_json::from_str(&state).expect("a saved state");
        let spend = line.get("spend").filter(|s| !s.is_null());
        let input = pause::segment_input(&pause::with_recording(&source.input), Some(Wake { state: &state, reenter: line["reenter"] == true }), spend, &suspend_at);
        let (driven, held) = crate::held::drive(&input, &mut store, waking.hand_over);
        woken.woken += 1;
        let (out, parks) = recorded(&driven);
        let label = format!("{run} | {}", line["label"].as_str().unwrap_or_default());
        let difference = if let Some(held) = held {
            Some(held)
        } else if json!(out) != line["out"] {
            let now = json!({ "done": driven.done, "requests": driven.requests });
            Some(match t.text(&line["out"]) {
                Some(then) => format!("output {}", first_json_difference(&parse(&then), &now, "")),
                None => format!("output differs (its full text was not kept; this build's begins {})", now.to_string().chars().take(300).collect::<String>()),
            })
        } else if json!(parks) != line["parks"] {
            let (then, now) = (line["parks"].as_array().cloned().unwrap_or_default(), parks);
            let k = (0..then.len().max(now.len())).find(|&k| then.get(k) != now.get(k)).unwrap_or(0);
            let detail = match (then.get(k), driven.parks.get(k)) {
                (Some(p), Some((_, args))) => match t.text(&p[2]) {
                    Some(saved) => first_json_difference(&parse(&saved), &args["state"], ""),
                    None => "no full text kept".into(),
                },
                (p, q) => format!("{p:?} | {:?}", q.map(|q| &q.0)),
            };
            Some(format!("park {k} saved another state: {detail}"))
        } else {
            None
        };
        if let Some(difference) = difference {
            woken.differences.push(format!("{program}: {label}: {difference}"));
            differed.insert(program);
        }
    }
    woken
}
