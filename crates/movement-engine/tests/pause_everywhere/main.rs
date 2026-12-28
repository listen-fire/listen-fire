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
//! Optional, each a number:
//!
//! - `PAUSE_EVERYWHERE_ALONE_EVERY` (10): pause alone at every n-th point (1 for all).
//! - `PAUSE_EVERYWHERE_CAP` (400): the most points a program is paused at;
//!   past it, a spread over its kinds of point.
//! - `PAUSE_EVERYWHERE_RECORDED_CAP` (24): the same, for the recorded bench inputs.
//! - `PAUSE_EVERYWHERE_OUTPUTS_EVERY` (50): keep every n-th program's outputs
//!   in full; the rest as hashes, except a run that differs from its
//!   straight run (and that straight run), whose outputs are kept in full.
//! - `PAUSE_EVERYWHERE_STATES_EVERY` (1): keep every n-th program's saved
//!   states in full; the rest as hashes.
//! - `PAUSE_EVERYWHERE_MAX_MB` (1000): the writing stops with a message
//!   before the folder passes this. No file passes 200 MB.
//!
//! `PAUSE_EVERYWHERE_HAND_OVER` (`eachStatement` or `held`) sets how every
//! segment the commands write or wake hands over its trace; absent, the
//! engine's default. Held, each segment is also driven after each statement
//! and the two compared (crate::held): a transcript written held compares
//! with one written after each statement, and a held difference is one of
//! the run's differences.
//!
//! And `PAUSE_EVERYWHERE_ONLY=<text>` runs only the programs whose name
//! holds it; `PAUSE_EVERYWHERE_WITHOUT=<id>,<id>` leaves those known
//! differences out, to show what each sets aside.

mod corpus;
mod cover;
mod fit;
mod held;
mod host;
mod pause;
mod transcript;
mod why;
mod within;
mod world;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Value as Json, json};

use corpus::Program;
use held::HandOver;
use pause::{Pausing, Run, With};
use transcript::Writer;

/// How a transcript is written.
struct Settings {
    alone_every: usize,
    cap: usize,
    recorded_cap: usize,
    outputs_every: usize,
    states_every: usize,
    max_bytes: usize,
    /// Known differences left out, by id.
    without: Vec<String>,
    hand_over: HandOver,
}

impl Settings {
    fn from_env() -> Settings {
        let number = |name: &str, default: usize| std::env::var(name).ok().map_or(default, |n| n.parse().unwrap_or_else(|_| panic!("{name} is a number")));
        Settings {
            alone_every: number("PAUSE_EVERYWHERE_ALONE_EVERY", 10),
            cap: number("PAUSE_EVERYWHERE_CAP", 400),
            recorded_cap: number("PAUSE_EVERYWHERE_RECORDED_CAP", 24),
            outputs_every: number("PAUSE_EVERYWHERE_OUTPUTS_EVERY", 50),
            states_every: number("PAUSE_EVERYWHERE_STATES_EVERY", 1),
            max_bytes: number("PAUSE_EVERYWHERE_MAX_MB", 1000) << 20,
            without: std::env::var("PAUSE_EVERYWHERE_WITHOUT").unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(String::from).collect(),
            hand_over: HandOver::from_env(),
        }
    }
}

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
    /// Runs compared with their straight run.
    compared: usize,
    /// Each known difference's id: the compared runs it applied to.
    applied: BTreeMap<String, usize>,
    capped: Vec<Json>,
    cut_short: Vec<String>,
    findings: Vec<String>,
}

/// What a run is judged by: the known differences, and how its trace is handed over.
struct Judged<'a> {
    known: &'a [&'a within::Known],
    hand_over: HandOver,
}

/// Runs `pausing` again with every output kept in full, so a run that
/// differs can be read; a finding if it does not repeat itself.
fn keep_in_full(writer: &mut Writer, program: &Program, pausing: &Pausing, before: &Run, judged: &Judged) -> Option<String> {
    let was = writer.keep_outputs;
    writer.keep_outputs = true;
    let again = pause::run(program, pausing, &mut With { keep: writer, known: judged.known, hand_over: judged.hand_over });
    writer.keep_outputs = was;
    let outs = |run: &Run| run.segments.iter().map(|s| s.out.clone()).collect::<Vec<_>>();
    (outs(&again) != outs(before)).then(|| format!("{}: the run gave other outputs when run again", program.name))
}

fn write(programs: &[Program], dir: &Path, settings: &Settings) -> Counts {
    let known = within::known(&settings.without);
    let known: Vec<&within::Known> = known.iter().collect();
    let mut writer = Writer::create(dir, settings.max_bytes);
    let mut counts = Counts::default();
    let mut nth_point = 0usize;
    let mut coverage = cover::Coverage::default();
    let started = Instant::now();
    for (n, program) in programs.iter().enumerate() {
        counts.programs += 1;
        writer.keep_states = n % settings.states_every == 0;
        writer.keep_outputs = n % settings.outputs_every == 0;
        let judged = Judged { known: &known, hand_over: settings.hand_over };
        let straight = pause::run(program, &Pausing::Straight, &mut With { keep: &mut writer, known: &known, hand_over: settings.hand_over });
        writer.run(program, "straight", &straight, &straight.held);
        counts.findings.extend(straight.held.iter().map(|d| format!("{} | straight | {d}", program.name)));
        let points = &straight.points;
        let cap =if program.recorded { settings.recorded_cap } else { settings.cap };
        let (all, at) = (points.all().len(), pause::spread(points, cap));
        if at.len() < all {
            counts.capped.push(json!({ "program": program.name, "points": all, "cap": cap }));
        }
        let mut straight_kept = writer.keep_outputs;
        let mut compare = |writer: &mut Writer, counts: &mut Counts, name: &str, pausing: &Pausing| {
            let paused = pause::run(program, pausing, &mut With { keep: writer, known: &known, hand_over: settings.hand_over });
            let (mut differences, applied) = within::differences(&straight.view, &paused.view, &paused.context(), &known);
            differences.extend(paused.held.iter().cloned());
            counts.compared += 1;
            for k in applied {
                *counts.applied.entry(known[k].id.clone()).or_default() += 1;
            }
            if !differences.is_empty() && !writer.keep_outputs {
                if !straight_kept {
                    differences.extend(keep_in_full(writer, program, &Pausing::Straight, &straight, &judged));
                    straight_kept = true;
                }
                differences.extend(keep_in_full(writer, program, pausing, &paused, &judged));
            }
            writer.run(program, name, &paused, &differences);
            counts.findings.extend(differences.iter().map(|d| format!("{} | {name} | {d}", program.name)));
            counts.segments += paused.segments.len();
            if paused.cut_short {
                counts.cut_short.push(format!("{} | {name}", program.name));
            }
            paused
        };
        let everywhere = compare(&mut writer, &mut counts, "everywhere", &Pausing::Everywhere { at: &at, frontier: at.len() == all });
        coverage.add(n, program.input["source"].as_str().unwrap_or_default(), &straight, &everywhere);
        counts.segments += straight.segments.len();
        counts.members_past_the_cap += points.members_past_the_cap;
        counts.own_waits += straight.own_waits;
        for address in everywhere.segments.iter().flat_map(|s| &s.spent) {
            *counts.points.entry(pause::kind_of(address, points).to_string()).or_default() += 1;
            nth_point += 1;
            if nth_point % settings.alone_every != 0 {
                continue;
            }
            compare(&mut writer, &mut counts, &format!("alone {address}"), &Pausing::Alone(address));
            counts.alone_runs += 1;
        }
        for (address, code) in &everywhere.refused {
            *counts.refused.entry(format!("{} ({code})", pause::kind_of(address, points))).or_default() += 1;
        }
    }
    let summary = json!({
        "languageVersion": movement_engine::embed::LANGUAGE_VERSION,
        "programs": counts.programs, "segments": counts.segments, "pointsByKind": counts.points,
        "points": counts.points.values().sum::<usize>(), "refusedByKind": counts.refused,
        "membersPastTheTraceCap": counts.members_past_the_cap, "ownWaitsWoken": counts.own_waits,
        "aloneRuns": counts.alone_runs, "aloneEvery": settings.alone_every, "cutShort": counts.cut_short,
        "cap": settings.cap, "recordedCap": settings.recorded_cap, "capped": counts.capped,
        "outputsEvery": settings.outputs_every, "statesEvery": settings.states_every,
        "compared": counts.compared, "appliedTo": counts.applied,
        "coverage": coverage.table(),
        "findings": counts.findings.len(),"seconds": started.elapsed().as_secs_f64(), "bytes": writer.bytes,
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
        programs.extend(corpus::harness_programs());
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
    write(&programs_from_env(), &folder("PAUSE_EVERYWHERE_OUT"), &Settings::from_env());
}

#[test]
#[ignore = "a command: says why programs stop before their first statement"]
fn why_programs_do_not_run() {
    for program in programs_from_env() {
        // An engine panic is a line of its own, so the programs after it still run.
        let v = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| why::judge(&program))).unwrap_or_else(|panic| {
            let why = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            why::Verdict { name: program.name.clone(), reached: false, why: format!("PANIC\t\t{why}") }
        });
        println!("WHY\t{}\t{}\t{}\t{}\t{}", v.reached, v.name, v.why.replace('\n', " "), program.left_out.join("; "), program.held_to_run);
    }
}

#[test]
#[ignore = "a command: prints the straight run's trace of the programs `PAUSE_EVERYWHERE_ONLY` names"]
fn dump_trace() {
    for program in programs_from_env() {
        let mut kept = host::Kept::new(program.cancel_after);
        let driven = host::drive(&pause::with_recording(&program.input), &mut kept);
        println!("PROGRAM {}", program.name);
        for entry in pause::trace_entries(&driven) {
            println!("{entry}");
        }
    }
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
    let woken = transcript::wake(&folder("PAUSE_EVERYWHERE_FROM"), &transcript::Waking { programs: &programs_from_env(), hand_over: HandOver::from_env() });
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
    own_programs_agree("pause_everywhere_own", HandOver::EngineDefault);
}

/// Held, every segment of the own programs hands over the trace a host
/// asking for it after each statement is handed, in fewer requests and
/// never later; and the transcript compares equal with one written
/// after each statement.
#[test]
fn own_programs_agree_with_their_trace_held() {
    let held = own_programs_agree("pause_everywhere_own_held", HandOver::Held);
    let each = own_programs_agree("pause_everywhere_own_each", HandOver::EachStatement);
    let found = transcript::compare(&each, &held);
    assert!(found.is_empty(), "{found:#?}");
}

fn own_programs_agree(name: &str, hand_over: HandOver) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let programs = corpus::own_programs();
    let settings = Settings { alone_every: 1, cap: usize::MAX, recorded_cap: usize::MAX, outputs_every: 1, states_every: 1, max_bytes: 200 << 20, without: Vec::new(), hand_over };
    let counts = write(&programs, &dir, &settings);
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
    let woken = transcript::wake(&dir, &transcript::Waking { programs: &programs, hand_over });
    assert!(woken.differences.is_empty(), "{:#?}", woken.differences);
    assert!(woken.woken > 100 && woken.without_full_state == 0, "{} woken, {} without a full state", woken.woken, woken.without_full_state);
    dir
}
