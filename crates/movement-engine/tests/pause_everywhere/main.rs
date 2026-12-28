//! Pause every program at every point where the engine can suspend, save
//! it, wake it, and compare: the paused run with the straight run in one
//! build, and two builds with each other.
//!
//! `cargo test` runs this tool's own programs (`own_programs_pause_everywhere_and_agree`).
//! The whole corpus runs by three explicit commands, in a release build
//! (`E` is `CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=5`; the corpus file is the
//! one the baseline folder keeps beside it):
//!
//! ```text
//! # 1. Write a transcript: every program straight, paused at every point at
//! #    once, and paused at a sample of points one at a time.
//! E PAUSE_EVERYWHERE_CORPUS=<baseline>/corpus.json PAUSE_EVERYWHERE_OUT=<folder> \
//!   cargo test --release --manifest-path crates/movement-engine/Cargo.toml \
//!   --test pause_everywhere -- --ignored --exact write_transcript --nocapture
//!
//! # 2. Compare two transcripts: the first difference per program.
//! E PAUSE_EVERYWHERE_A=<folder> PAUSE_EVERYWHERE_B=<folder> \
//!   cargo test --release --manifest-path crates/movement-engine/Cargo.toml \
//!   --test pause_everywhere -- --ignored --exact compare_transcripts --nocapture
//!
//! # 3. Wake every state another build saved under this build, and compare
//! #    each continuation with what that build recorded.
//! E PAUSE_EVERYWHERE_CORPUS=<baseline>/corpus.json PAUSE_EVERYWHERE_FROM=<folder> \
//!   cargo test --release --manifest-path crates/movement-engine/Cargo.toml \
//!   --test pause_everywhere -- --ignored --exact wake_transcript --nocapture
//! ```
//!
//! A built copy of this test program takes the same arguments after its
//! own path (`<copy> --ignored --exact wake_transcript --nocapture`).
//!
//! Optional: `PAUSE_EVERYWHERE_ALONE_EVERY=n` pauses alone at every n-th
//! point (default 10; 1 for all), `PAUSE_EVERYWHERE_ONLY=<text>` runs only
//! the programs whose name holds it.

mod corpus;
mod host;
mod pause;
mod transcript;
mod within;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::json;

use corpus::Program;
use pause::Pausing;

/// What a transcript's writing counted.
#[derive(Default)]
struct Counts {
    programs: usize,
    segments: usize,
    points: BTreeMap<String, usize>,
    refused: BTreeMap<String, usize>,
    members_past_the_cap: usize,
    own_waits: usize,
    alone_runs: usize,
    cut_short: Vec<String>,
    findings: Vec<String>,
}

fn write(programs: &[Program], dir: &Path, alone_every: usize) -> Counts {
    let known = within::known();
    let known: Vec<&within::Known> = known.iter().collect();
    let mut writer = transcript::Writer::create(dir);
    let mut counts = Counts::default();
    let mut nth_point = 0usize;
    let started = Instant::now();
    for program in programs {
        counts.programs += 1;
        let straight = pause::run(program, Pausing::Straight);
        let points = pause::points_of(&straight);
        let everywhere = pause::run(program, Pausing::Everywhere(&points));
        let differences = within::differences(&straight, &everywhere, &known);
        counts.members_past_the_cap += points.members_past_the_cap;
        counts.own_waits += straight.segments.iter().flat_map(|s| &s.driven.parks).filter(|(m, _)| m != "commitSuspension").count();
        writer.run(program, "straight", &straight, &[]);
        writer.run(program, "everywhere", &everywhere, &differences);
        counts.findings.extend(differences.iter().map(|d| format!("{} | everywhere | {d}", program.name)));
        for run in [&straight, &everywhere] {
            counts.segments += run.segments.len();
            if run.cut_short {
                counts.cut_short.push(program.name.clone());
            }
        }
        for address in everywhere.segments.iter().flat_map(|s| &s.spent) {
            *counts.points.entry(pause::kind_of(address, &points).to_string()).or_default() += 1;
            nth_point += 1;
            if nth_point % alone_every != 0 {
                continue;
            }
            let alone = pause::run(program, Pausing::Alone(address));
            let differences = within::differences(&straight, &alone, &known);
            let name = format!("alone {address}");
            writer.run(program, &name, &alone, &differences);
            counts.findings.extend(differences.iter().map(|d| format!("{} | {name} | {d}", program.name)));
            counts.segments += alone.segments.len();
            counts.alone_runs += 1;
        }
        for (address, code) in &everywhere.refused {
            *counts.refused.entry(format!("{} ({code})", pause::kind_of(address, &points))).or_default() += 1;
        }
    }
    let summary = json!({
        "languageVersion": movement_engine::embed::LANGUAGE_VERSION,
        "programs": counts.programs, "segments": counts.segments, "pointsByKind": counts.points,
        "points": counts.points.values().sum::<usize>(), "refusedByKind": counts.refused,
        "membersPastTheTraceCap": counts.members_past_the_cap, "ownWaitsWoken": counts.own_waits,
        "aloneRuns": counts.alone_runs, "aloneEvery": alone_every, "cutShort": counts.cut_short,
        "findings": counts.findings.len(), "seconds": started.elapsed().as_secs_f64(), "bytes": writer.bytes,
        "knownDifferences": known.iter().map(|k| json!({ "id": k.id, "stream": k.stream, "contract": k.contract, "reason": k.reason })).collect::<Vec<_>>(),
    });
    writer.finish(dir, &summary);
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
    for finding in &counts.findings {
        println!("FINDING {finding}");
    }
    counts
}

fn chosen(programs: Vec<Program>) -> Vec<Program> {
    let only = std::env::var("PAUSE_EVERYWHERE_ONLY").unwrap_or_default();
    programs.into_iter().filter(|p| p.name.contains(&only)).collect()
}

fn programs_from_env() -> Vec<Program> {
    let mut programs = corpus::own_programs();
    if let Ok(path) = std::env::var("PAUSE_EVERYWHERE_CORPUS") {
        programs.extend(corpus::corpus_programs(&path));
    }
    chosen(programs)
}

fn folder(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("set {name} to a transcript folder")))
}

#[test]
#[ignore = "a command: writes a transcript (see the top of this file)"]
fn write_transcript() {
    let alone_every = std::env::var("PAUSE_EVERYWHERE_ALONE_EVERY").ok().and_then(|n| n.parse().ok()).unwrap_or(10);
    write(&programs_from_env(), &folder("PAUSE_EVERYWHERE_OUT"), alone_every);
}

#[test]
#[ignore = "a command: compares two transcripts (see the top of this file)"]
fn compare_transcripts() {
    let found = transcript::compare(&folder("PAUSE_EVERYWHERE_A"), &folder("PAUSE_EVERYWHERE_B"));
    for line in &found {
        println!("DIFFERS {line}");
    }
    println!("{} programs differ", found.len());
    assert!(found.is_empty(), "{} programs differ", found.len());
}

#[test]
#[ignore = "a command: wakes another build's saved states (see the top of this file)"]
fn wake_transcript() {
    let woken = transcript::wake(&folder("PAUSE_EVERYWHERE_FROM"), &programs_from_env());
    for line in &woken.differences {
        println!("DIFFERS {line}");
    }
    let summary = json!({ "woken": woken.woken, "withoutFullState": woken.without_full_state, "programsThatDiffer": woken.differences.len() });
    println!("{summary}");
    assert!(woken.differences.is_empty(), "{summary}");
}

/// The tool's own programs, each paused at every point at once and at each
/// point alone, agree with their straight runs; the transcript they write
/// compares equal with itself and every state in it wakes to what it
/// recorded. So every command runs on every `cargo test`.
#[test]
fn own_programs_pause_everywhere_and_agree() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("pause_everywhere_own");
    let programs = corpus::own_programs();
    let counts = write(&programs, &dir, 1);
    assert!(counts.findings.is_empty(), "{:#?}", counts.findings);
    assert!(counts.cut_short.is_empty(), "{:?}", counts.cut_short);
    // Each kind of place the own programs are written to reach.
    for kind in [
        "before a statement of the run's own body",
        "before a statement of a function's body",
        "before a statement of an `if` arm or a parallel arm",
        "before a statement of a collection function's member",
        "before a statement of a walk's block, in one iteration",
        "before a function's call",
        "before a collection function's call",
        "before a call the trace names nothing of (a plugin's, a nested call's)",
    ] {
        assert!(counts.points.get(kind).is_some_and(|n| *n > 0), "no point of the kind {kind:?}: {:?}", counts.points);
    }
    assert!(counts.refused.keys().any(|k| k.starts_with("before a call a walk's WHERE or ORDER BY makes")), "{:?}", counts.refused);
    assert!(transcript::compare(&dir, &dir).is_empty());
    let woken = transcript::wake(&dir, &programs);
    assert!(woken.differences.is_empty(), "{:#?}", woken.differences);
    assert!(woken.woken > 100 && woken.without_full_state == 0, "{} woken, {} without a full state", woken.woken, woken.without_full_state);
}
