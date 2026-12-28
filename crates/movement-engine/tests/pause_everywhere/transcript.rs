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
//! - `blobs.jsonl`: `{sha, text}`, each output and state once, in full.
//! - `summary.json`: the counts and the time.
//!
//! Two builds are compared line by line on the hashes, and where a hash
//! differs the full texts show the first member that differs. A state one
//! build saved is woken by another from its full text.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufWriter, Write};
use std::path::Path;

use serde_json::{Value as Json, json};

use crate::corpus::Program;
use crate::host::{self, Kept, sha256};
use crate::pause::{self, Run};

pub struct Writer {
    transcript: BufWriter<std::fs::File>,
    blobs: BufWriter<std::fs::File>,
    seen: BTreeSet<String>,
    pub bytes: usize,
}

impl Writer {
    pub fn create(dir: &Path) -> Writer {
        std::fs::create_dir_all(dir).expect("the transcript folder");
        let file = |name: &str| BufWriter::new(std::fs::File::create(dir.join(name)).expect("a transcript file"));
        Writer { transcript: file("transcript.jsonl"), blobs: file("blobs.jsonl"), seen: BTreeSet::new(), bytes: 0 }
    }

    /// Keeps `text` once, by its hash.
    fn blob(&mut self, text: String) -> String {
        let sha = sha256(&text);
        if self.seen.insert(sha.clone()) {
            let line = json!({ "sha": sha, "text": text }).to_string();
            self.bytes += line.len() + 1;
            writeln!(self.blobs, "{line}").expect("a blob written");
        }
        sha
    }

    fn line(&mut self, line: Json) {
        let line = line.to_string();
        self.bytes += line.len() + 1;
        writeln!(self.transcript, "{line}").expect("a transcript line written");
    }

    pub fn run(&mut self, program: &Program, name: &str, run: &Run, differences: &[String]) {
        let spent: Vec<&String> = run.segments.iter().flat_map(|s| &s.spent).collect();
        self.line(json!({
            "line": "run", "program": program.name, "run": name, "handed": run.handed, "spent": spent,
            "refused": run.refused, "cutShort": run.cut_short, "segments": run.segments.len(), "differences": differences,
        }));
        let index: BTreeMap<&String, usize> = run.handed.iter().enumerate().map(|(i, a)| (a, i)).collect();
        for segment in &run.segments {
            let resume = segment.resume.as_ref().map(|state| self.blob(state.to_string()));
            let kept = segment.kept.as_ref().map(|kept| self.blob(kept.to_string()));
            let out = self.blob(json!({ "done": segment.driven.done, "requests": segment.driven.requests }).to_string());
            let parks: Vec<Json> = segment.driven.parks.iter().map(|(method, args)| json!([method, args["address"], self.blob(args["state"].to_string())])).collect();
            let handed: Vec<usize> = segment.suspend_at.iter().map(|a| index[a]).collect();
            self.line(json!({
                "line": "segment", "program": program.name, "run": name, "label": segment.label, "resume": resume, "reenter": segment.reenter,
                "kept": kept, "suspendAt": bits(&handed, run.handed.len()), "out": out, "parks": parks, "spent": segment.spent,
            }));
        }
    }

    pub fn finish(mut self, dir: &Path, summary: &Json) {
        self.transcript.flush().expect("the transcript flushed");
        self.blobs.flush().expect("the blobs flushed");
        std::fs::write(dir.join("summary.json"), serde_json::to_string_pretty(summary).unwrap()).expect("the summary written");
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

pub struct Transcript {
    pub lines: Vec<Json>,
    blobs: BTreeMap<String, String>,
}

impl Transcript {
    pub fn read(dir: &Path) -> Transcript {
        let lines = |name: &str| -> Vec<Json> {
            let file = std::fs::File::open(dir.join(name)).unwrap_or_else(|e| panic!("{}: {e}", dir.join(name).display()));
            std::io::BufReader::new(file).lines().map(|l| serde_json::from_str(&l.expect("a line")).expect("a JSON line")).collect()
        };
        let blobs = lines("blobs.jsonl").into_iter().map(|b| (b["sha"].as_str().unwrap().to_string(), b["text"].as_str().unwrap().to_string())).collect();
        Transcript { lines: lines("transcript.jsonl"), blobs }
    }

    fn text(&self, sha: &Json) -> Option<&String> {
        sha.as_str().and_then(|sha| self.blobs.get(sha))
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

fn blob_difference(a: &Transcript, b: &Transcript, sha_a: &Json, sha_b: &Json) -> String {
    match (a.text(sha_a), b.text(sha_b)) {
        (Some(x), Some(y)) => {
            let parse = |t: &str| serde_json::from_str::<Json>(t).unwrap_or(Json::String(t.into()));
            first_json_difference(&parse(x), &parse(y), "")
        }
        _ => format!("{sha_a} | {sha_b} (no full text kept)"),
    }
}

/// Command 5: the first difference per program between two transcripts.
pub fn compare(a: &Path, b: &Path) -> Vec<String> {
    let (ta, tb) = (Transcript::read(a), Transcript::read(b));
    let by_program = |t: &Transcript| {
        let mut programs: BTreeMap<String, Vec<Json>> = BTreeMap::new();
        for line in &t.lines {
            programs.entry(line["program"].as_str().unwrap_or_default().to_string()).or_default().push(line.clone());
        }
        programs
    };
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
            let member = ["out", "resume", "kept", "suspendAt", "parks", "spent", "handed", "refused", "differences", "segments"].into_iter().find(|m| x.get(*m) != y.get(*m)).unwrap_or("?");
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

pub struct Woken {
    pub woken: usize,
    pub without_full_state: usize,
    pub differences: Vec<String>,
}

/// Command 6: each state the transcript at `from` saved, woken under this
/// build with what the writing build handed its wake, and its
/// continuation compared with what that build recorded. The first
/// difference per program.
pub fn wake(from: &Path, programs: &[Program]) -> Woken {
    let t = Transcript::read(from);
    let by_name: BTreeMap<&str, &Program> = programs.iter().map(|p| (p.name.as_str(), p)).collect();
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
        let (Some(state), kept) = (t.text(&line["resume"]), line.get("kept").filter(|k| !k.is_null()).map(|k| t.text(k))) else {
            woken.without_full_state += 1;
            continue;
        };
        let mut store = match kept {
            Some(Some(kept)) => Kept::from_json(&serde_json::from_str(kept).expect("a kept store")),
            Some(None) => {
                woken.without_full_state += 1;
                continue;
            }
            None => Kept::default(),
        };
        let suspend_at = unbits(line["suspendAt"].as_str().unwrap_or_default(), &handed[&(program.clone(), run.clone())]);
        let state: Json = serde_json::from_str(state).expect("a saved state");
        let input = pause::segment_input(&pause::with_recording(&source.input), Some(&state), line["reenter"] == true, &suspend_at);
        let driven = host::drive(&input, &mut store);
        woken.woken += 1;
        let (out, parks) = recorded(&driven);
        let label = format!("{run} | {}", line["label"].as_str().unwrap_or_default());
        let difference = if json!(out) != line["out"] {
            let now = json!({ "done": driven.done, "requests": driven.requests });
            let then = t.text(&line["out"]).and_then(|text| serde_json::from_str::<Json>(text).ok());
            Some(match then {
                Some(then) => format!("output {}", first_json_difference(&then, &now, "")),
                None => "output differs (no full text kept)".into(),
            })
        } else if json!(parks) != line["parks"] {
            let (then, now) = (line["parks"].as_array().cloned().unwrap_or_default(), parks);
            let k = (0..then.len().max(now.len())).find(|&k| then.get(k) != now.get(k)).unwrap_or(0);
            let detail = match (then.get(k), driven.parks.get(k)) {
                (Some(p), Some((_, args))) => match t.text(&p[2]).and_then(|text| serde_json::from_str::<Json>(text).ok()) {
                    Some(saved) => first_json_difference(&saved, &args["state"], ""),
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
