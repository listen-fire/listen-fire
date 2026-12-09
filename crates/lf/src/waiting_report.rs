//! What `listen-fire check` says about the runs that are waiting: a parked run
//! that later reaches a `fire` starts a run of that function on the project's
//! text as it is then, so a function gone or no longer taking what the run
//! holds fails the fire. The comparison is the engine's (`waiting_fires`);
//! this reads the waiting runs out of the project's store, hands them over a
//! page at a time and words what comes back as warnings.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use serde_json::{Value as Json, json};

use crate::backend::{RunHostStore, StoreSpec, open_store_reading};
use crate::store::{ParkedState, RunInput};
use crate::check::FileDiagnostic;
use crate::json::Js;
use crate::project::Project;
use crate::sources::MovementFile;
use crate::wire::{Hv, Wire};

/// How many parked states one engine call is asked about.
const PAGE: i64 = 50;
/// How many run ids a warning names; the JSON diagnostic carries them all.
const NAMED: usize = 3;

pub const WAITING_FIRE: &str = "MOV_WAITING_FIRE";
pub const WAITING_UNCOMPARED: &str = "MOV_WAITING_UNCOMPARED";

/// A warning of the report: a diagnostic of one file, with the waiting runs
/// and the engine's code for how the fire fails when it has them.
pub struct WaitingDiagnostic {
    pub path: PathBuf,
    pub diagnostic: FileDiagnostic,
    pub runs: Vec<String>,
    pub fails: Option<String>,
}

/// What the report found: its warnings, and why it stopped short when it did.
/// A report that stopped keeps what it had gathered: a partial report that
/// says it is partial beats none.
#[derive(Default)]
pub struct Report {
    pub warnings: Vec<WaitingDiagnostic>,
    /// `waiting runs were not compared: <this>`, for the host to say.
    pub stopped: Option<String>,
}

impl Report {
    fn stopped(why: String) -> Report {
        Report { warnings: Vec::new(), stopped: Some(why) }
    }
}

/// The two reads of the store the report makes, and the one it makes of the
/// source store: what a fake can stand in for.
trait WaitingStore {
    fn parked_states(&self, after: Option<(&str, &str)>, limit: i64) -> Result<Option<Vec<ParkedState>>, String>;
    fn run(&self, id: &str) -> Result<Option<RunInput>, String>;
    /// The library text kept under `hash`; None when the store holds none or cannot say.
    fn source(&self, hash: &str) -> Option<String>;
}

struct Held<'s>(&'s dyn RunHostStore);

impl WaitingStore for Held<'_> {
    fn parked_states(&self, after: Option<(&str, &str)>, limit: i64) -> Result<Option<Vec<ParkedState>>, String> {
        self.0.parked_states(after, limit).map_err(|e| e.to_string())
    }

    fn run(&self, id: &str) -> Result<Option<RunInput>, String> {
        self.0.run_input(id).map_err(|e| e.to_string())
    }

    fn source(&self, hash: &str) -> Option<String> {
        // As a resume loads it (`park.sources.load` in segment.rs).
        self.0.get_source(self.0.tenant(), hash).ok().flatten()
    }
}

/// The report for `files` (the project's text now) and `catalog`, from the
/// store `spec` names. A store that does not exist is never created: no run
/// waits in it.
pub fn report(project: &Project, spec: &Result<StoreSpec, String>, files: &[MovementFile], catalog: &Js) -> Report {
    let spec = match spec {
        Ok(spec) => spec,
        Err(why) => return Report::stopped(why.clone()),
    };
    if let StoreSpec::Sqlite(path) = spec {
        if !path.exists() {
            return Report::default();
        }
    }
    let catalog: Json = match serde_json::from_str(&catalog.to_json()) {
        Ok(catalog) => catalog,
        Err(e) => return Report::stopped(format!("the catalog does not read: {e}")),
    };
    let mut ask = |request: &Json| movement_engine::with_room(|| movement_engine::waiting_fires::waiting_fires(request));
    report_of(spec, (&project.movements_dir, files, &catalog), &mut ask)
}

/// `report` once the engine and the catalog are in hand. The store is opened
/// to read only (a check never creates or upgrades a state file), so a state
/// file from another release fails at a read and is said so.
fn report_of(spec: &StoreSpec, texts: (&Path, &[MovementFile], &Json), ask: &mut dyn FnMut(&Json) -> Json) -> Report {
    let store = match open_store_reading(spec) {
        Ok(store) => store,
        Err(why) => return Report::stopped(why),
    };
    let mut report = compare(&Held(store.as_ref()), &spec.display(), texts, ask);
    if let (StoreSpec::Sqlite(path), Some(why)) = (spec, &report.stopped) {
        if why.contains("no such table") || why.contains("no such column") {
            report.stopped = Some(format!(
                "the state file {} is from another release of listen-fire: if it is older, any command that opens it (such as `listen-fire runs list`) brings it up to date; if it is newer, use the release that wrote it",
                path.display()
            ));
        }
    }
    report
}

/// The waiting runs of `store` held to `files`, `ask` being the engine's
/// `waiting_fires`.
fn compare(store: &dyn WaitingStore, store_name: &str, texts: (&Path, &[MovementFile], &Json), ask: &mut dyn FnMut(&Json) -> Json) -> Report {
    let (movements_dir, files, catalog) = texts;
    let mut gathered = Gathered::default();
    let stopped = gather(store, store_name, (files, catalog), ask, &mut gathered).err();
    Report { warnings: gathered.warnings(movements_dir, files), stopped }
}

fn gather(store: &dyn WaitingStore, store_name: &str, texts: (&[MovementFile], &Json), ask: &mut dyn FnMut(&Json) -> Json, gathered: &mut Gathered) -> Result<(), String> {
    let (files, catalog) = texts;
    let mut reading = Reading { store, runs: HashMap::new(), sources: HashMap::new() };
    let mut after: Option<(String, String)> = None;
    loop {
        let cursor = after.as_ref().map(|(run, address)| (run.as_str(), address.as_str()));
        let page = match store.parked_states(cursor, PAGE).map_err(|e| format!("{store_name}: {e}"))? {
            Some(page) => page,
            None => return Err(format!("{store_name} does not list waiting runs")),
        };
        let Some(last) = page.last() else { return Ok(()) };
        after = Some((last.run_id.clone(), last.address.clone()));
        let full = page.len() as i64 >= PAGE;
        let mut asked = Vec::new();
        let mut files_of = HashMap::new();
        for parked in &page {
            let Some(run) = reading.run(&parked.run_id)? else { continue };
            // A state that did not read cannot be compared; the page goes on.
            if !matches!(parked.state, Js::Obj(_)) {
                gathered.uncompared.insert(parked.run_id.clone());
                continue;
            }
            let own = files.iter().find(|f| f.name == run.file).map(|f| f.source.clone());
            asked.push(json!({
                "id": parked.run_id,
                "source": run.source,
                "movementName": run.movement_name,
                "libraries": reading.libraries(&parked.state),
                "state": wire_state(&parked.state),
                "own": own,
            }));
            files_of.insert(parked.run_id.clone(), run.file.clone());
        }
        if !asked.is_empty() {
            let answer = ask(&json!({ "catalog": catalog, "runs": asked }));
            if let Some(error) = answer.pointer("/error/message").and_then(Json::as_str) {
                return Err(format!("the waiting runs could not be compared: {error}"));
            }
            gathered.add(&answer, &files_of);
            // The engine counts fires, not runs: it adds one for each place a
            // run waits at, and a run on two pages is asked about twice. To
            // say how many RUNS have a fire it could not compare, each run of a
            // page that had any is asked about again on its own.
            if answer.get("unjudged").and_then(Json::as_u64).unwrap_or(0) > 0 {
                gathered.note_uncompared(&asked, catalog, ask)?;
            }
        }
        if !full {
            return Ok(());
        }
    }
}

/// A run the report looks at: its file as the project names it, its saved
/// root text and the function it was asked to run.
struct RunFile {
    file: String,
    source: String,
    movement_name: Option<String>,
}

struct Reading<'s> {
    store: &'s dyn WaitingStore,
    /// Each run read once: `None` for one the report leaves out.
    runs: HashMap<String, Option<std::rc::Rc<RunFile>>>,
    sources: HashMap<String, Option<String>>,
}

impl Reading<'_> {
    fn run(&mut self, id: &str) -> Result<Option<std::rc::Rc<RunFile>>, String> {
        if let Some(known) = self.runs.get(id) {
            return Ok(known.clone());
        }
        let read = self.read_run(id)?;
        self.runs.insert(id.to_string(), read.clone());
        Ok(read)
    }

    fn read_run(&self, id: &str) -> Result<Option<std::rc::Rc<RunFile>>, String> {
        let Some(row) = self.store.run(id)? else { return Ok(None) };
        let Ok(facts) = Js::parse(row.input.as_bytes()) else { return Ok(None) };
        // A dry run starts nothing at a `fire`.
        if matches!(facts.get("dryRun"), Some(Js::Bool(true))) {
            return Ok(None);
        }
        let Some(source) = facts.get("source").and_then(Js::as_str) else { return Ok(None) };
        // A run reaches a fire only through its own text or a library it
        // imports, so a text with neither word has nothing to compare.
        if !source.contains("fire") && !source.contains("import") {
            return Ok(None);
        }
        let movement_name = facts.get("movementName").and_then(Js::as_str).map(str::to_string);
        Ok(Some(std::rc::Rc::new(RunFile { file: row.file, source: source.to_string(), movement_name })))
    }

    /// The library texts a parked state pins, as a resume reads them
    /// (`pin_libraries` in the engine's run.rs): its text, else the text kept
    /// under its hash. One that cannot be read is left out, and the engine
    /// counts the state as one it could not compare (a resume refuses).
    fn libraries(&mut self, state: &Js) -> BTreeMap<String, String> {
        let mut texts = BTreeMap::new();
        for library in state.get("libraries").and_then(Js::as_array).unwrap_or_default() {
            let Some(path) = library.get("path").and_then(Js::as_str) else { continue };
            let text = match (library.get("source").and_then(Js::as_str), library.get("hash").and_then(Js::as_str)) {
                (Some(source), _) => Some(source.to_string()),
                (None, Some(hash)) => self.source_under(hash),
                (None, None) => None,
            };
            if let Some(text) = text {
                texts.insert(path.to_string(), text);
            }
        }
        texts
    }

    fn source_under(&mut self, hash: &str) -> Option<String> {
        if let Some(known) = self.sources.get(hash) {
            return known.clone();
        }
        let read = self.store.source(hash);
        self.sources.insert(hash.to_string(), read.clone());
        read
    }
}

/// A parked state as the engine is handed it on a resume.
fn wire_state(state: &Js) -> Json {
    let mut wire = Wire::default();
    let mut state = Hv::of_js(state);
    crate::park_files::in_park_state(&mut wire, &mut state);
    wire.write(&state)
}

/// Where a finding belongs: the declaring file's name (an import path),
/// where in it, and what is said.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    file: String,
    at: Option<(u64, u64)>,
    function: String,
    fails: String,
    parameter: Option<String>,
    argument: Option<String>,
    message: String,
}

#[derive(Default)]
struct Gathered {
    findings: BTreeMap<Key, BTreeSet<String>>,
    /// The waiting runs with a fire the engine could not compare.
    uncompared: BTreeSet<String>,
}

impl Gathered {
    fn add(&mut self, answer: &Json, run_files: &HashMap<String, String>) {
        for finding in answer.get("findings").and_then(Json::as_array).into_iter().flatten() {
            let runs: Vec<String> = finding.get("runs").and_then(Json::as_array).into_iter().flatten().filter_map(|id| id.as_str().map(str::to_string)).collect();
            let text = |key: &str| finding.get(key).and_then(Json::as_str).map(str::to_string);
            let target = finding.get("target");
            let at = target.and_then(|t| t.get("at")).and_then(Json::as_array).and_then(|at| Some((at.first()?.as_u64()?, at.get(1)?.as_u64()?)));
            // The fired function's declaration is in the library the target
            // names, else in the file the runs it holds for were started in.
            let declaring = target.and_then(|t| t.get("file")).and_then(Json::as_str).map(str::to_string);
            for (file, runs) in group_by_file(declaring, &runs, run_files) {
                let key = Key {
                    file,
                    at,
                    function: text("function").unwrap_or_default(),
                    fails: text("fails").unwrap_or_default(),
                    parameter: text("parameter"),
                    argument: text("argument"),
                    message: text("message").unwrap_or_default(),
                };
                self.findings.entry(key).or_default().extend(runs);
            }
        }
    }

    /// Ask the engine about each run of `asked` alone; those it could not
    /// fully compare are noted by id.
    fn note_uncompared(&mut self, asked: &[Json], catalog: &Json, ask: &mut dyn FnMut(&Json) -> Json) -> Result<(), String> {
        let ids: BTreeSet<&str> = asked.iter().filter_map(|entry| entry.get("id").and_then(Json::as_str)).collect();
        for id in ids {
            let own: Vec<&Json> = asked.iter().filter(|entry| entry.get("id").and_then(Json::as_str) == Some(id)).collect();
            let answer = ask(&json!({ "catalog": catalog, "runs": own }));
            if let Some(error) = answer.pointer("/error/message").and_then(Json::as_str) {
                return Err(format!("the waiting runs could not be compared: {error}"));
            }
            if answer.get("unjudged").and_then(Json::as_u64).unwrap_or(0) > 0 {
                self.uncompared.insert(id.to_string());
            }
        }
        Ok(())
    }

    fn warnings(&self, movements_dir: &Path, files: &[MovementFile]) -> Vec<WaitingDiagnostic> {
        let path_of = |name: &str| files.iter().find(|f| f.name == name).map_or_else(|| movements_dir.join(format!("{name}.mvt")), |f| f.path.clone());
        let mut warnings: Vec<WaitingDiagnostic> = self
            .findings
            .iter()
            .map(|(key, runs)| {
                let (line, column) = key.at.map_or((1, 1), |(line, column)| (line as usize, column as usize));
                WaitingDiagnostic {
                    path: path_of(&key.file),
                    diagnostic: FileDiagnostic {
                        line,
                        column,
                        end_line: line,
                        end_column: column,
                        code: WAITING_FIRE.into(),
                        message: finding_message(&key.function, &key.message, runs),
                        severity: "warning",
                        fix: None,
                        hint: None,
                    },
                    runs: runs.iter().cloned().collect(),
                    fails: Some(key.fails.clone()),
                }
            })
            .collect();
        warnings.sort_by(|a, b| (&a.path, a.diagnostic.line, a.diagnostic.column).cmp(&(&b.path, b.diagnostic.line, b.diagnostic.column)));
        if !self.uncompared.is_empty() {
            let anchor = files.first().map_or_else(|| movements_dir.to_path_buf(), |f| f.path.clone());
            warnings.push(WaitingDiagnostic {
                path: anchor,
                diagnostic: FileDiagnostic {
                    line: 1,
                    column: 1,
                    end_line: 1,
                    end_column: 1,
                    code: WAITING_UNCOMPARED.into(),
                    message: uncompared_message(self.uncompared.len()),
                    severity: "warning",
                    fix: None,
                    hint: None,
                },
                runs: self.uncompared.iter().cloned().collect(),
                fails: None,
            });
        }
        warnings
    }
}

/// The declaring file of each run's finding: the target's library when it
/// names one, else the file the run was started in.
fn group_by_file(declaring: Option<String>, runs: &[String], run_files: &HashMap<String, String>) -> BTreeMap<String, Vec<String>> {
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for run in runs {
        let file = declaring.clone().or_else(|| run_files.get(run).cloned());
        if let Some(file) = file {
            grouped.entry(file).or_default().push(run.clone());
        }
    }
    grouped
}

/// The engine counts the fires it could not compare, not the runs; this says
/// how many runs have at least one.
fn uncompared_message(runs: usize) -> String {
    let count = if runs == 1 { "1 waiting run".to_string() } else { format!("{runs} waiting runs") };
    format!("fires of {count} could not be compared with the current text: the saved text or state could not be read, or the types involved could not be compared between the two texts; those fires are neither cleared nor reported")
}

fn finding_message(function: &str, why: &str, runs: &BTreeSet<String>) -> String {
    let n = runs.len();
    let named: Vec<&str> = runs.iter().take(NAMED).map(String::as_str).collect();
    let more = if n > NAMED { format!(" and {} more", n - NAMED) } else { String::new() };
    let count = if n == 1 { "1 waiting run".to_string() } else { format!("{n} waiting runs") };
    let which = if n == 1 { "run" } else { "runs" };
    format!("{count} may fail at `fire {function}`: {why} ({which} {}{more})", named.join(", "))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn the_warning_names_three_runs_and_counts_the_rest() {
        let runs: BTreeSet<String> = ["a", "b", "c", "d", "e"].iter().map(|s| s.to_string()).collect();
        assert_eq!(finding_message("Decide", "it is gone", &runs), "5 waiting runs may fail at `fire Decide`: it is gone (runs a, b, c and 2 more)");
        let one: BTreeSet<String> = ["a"].iter().map(|s| s.to_string()).collect();
        assert_eq!(finding_message("Decide", "it is gone", &one), "1 waiting run may fail at `fire Decide`: it is gone (run a)");
        let three: BTreeSet<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(finding_message("Decide", "x", &three), "3 waiting runs may fail at `fire Decide`: x (runs a, b, c)");
    }

    const FIRING: &str = "function main() {\n  fire Decide(1)\n}\n";

    fn parked(run: &str, address: &str) -> ParkedState {
        ParkedState { run_id: run.into(), address: address.into(), state: Js::parse(b"{}").unwrap() }
    }

    fn row(file: &str, input: &str) -> RunInput {
        RunInput { file: file.into(), input: input.into() }
    }

    fn input_of(source: &str) -> String {
        json!({ "source": source }).to_string()
    }

    /// A store holding parked states in the order the real one lists them.
    #[derive(Default)]
    struct Fake {
        states: Vec<ParkedState>,
        rows: HashMap<String, RunInput>,
        /// `parked_states` answers `None`: the store cannot list them.
        unlisted: bool,
        /// The call (from 0) of `parked_states` that errors.
        failing_page: Option<usize>,
        cursors: RefCell<Vec<Option<(String, String)>>>,
    }

    impl Fake {
        fn with_run(mut self, id: &str, file: &str, input: String, addresses: &[&str]) -> Fake {
            self.rows.insert(id.into(), row(file, &input));
            self.states.extend(addresses.iter().map(|a| parked(id, a)));
            self.states.sort_by(|a, b| (&a.run_id, &a.address).cmp(&(&b.run_id, &b.address)));
            self
        }

        /// `runs` runs of `FIRING` in `file`, three states each: the 50th
        /// state of a page of 50 falls inside a run.
        fn crowd(runs: usize, file: &str) -> Fake {
            let mut fake = Fake::default();
            for n in 0..runs {
                fake = fake.with_run(&format!("r{n:03}"), file, input_of(FIRING), &["a0", "a1", "a2"]);
            }
            fake
        }
    }

    impl WaitingStore for Fake {
        fn parked_states(&self, after: Option<(&str, &str)>, limit: i64) -> Result<Option<Vec<ParkedState>>, String> {
            let call = self.cursors.borrow().len();
            self.cursors.borrow_mut().push(after.map(|(r, a)| (r.to_string(), a.to_string())));
            if self.failing_page == Some(call) {
                return Err("the connection was lost".into());
            }
            if self.unlisted {
                return Ok(None);
            }
            let page = self.states.iter().filter(|s| after.is_none_or(|(r, a)| (s.run_id.as_str(), s.address.as_str()) > (r, a))).take(limit as usize).cloned().collect();
            Ok(Some(page))
        }

        fn run(&self, id: &str) -> Result<Option<RunInput>, String> {
            Ok(self.rows.get(id).map(|r| row(&r.file, &r.input)))
        }

        fn source(&self, _hash: &str) -> Option<String> {
            None
        }
    }

    /// The engine as a test answers it: every run of a request fails at
    /// `fire Decide`, each run named once however many places it waits at;
    /// `uncompared` names the runs one of whose fires it cannot compare, and
    /// it adds one to `unjudged` for each entry of such a run, as the engine
    /// does for each place a run waits at.
    #[derive(Default)]
    struct Engine {
        requests: RefCell<Vec<Vec<(String, Option<String>)>>>,
        uncompared: Vec<&'static str>,
        /// The call (from 0) that answers an error.
        failing_call: Option<usize>,
    }

    impl Engine {
        fn answer(&self, request: &Json) -> Json {
            let entries: Vec<(String, Option<String>)> = request["runs"].as_array().unwrap().iter().map(|r| (r["id"].as_str().unwrap().to_string(), r["own"].as_str().map(str::to_string))).collect();
            let call = self.requests.borrow().len();
            self.requests.borrow_mut().push(entries.clone());
            if self.failing_call == Some(call) {
                return json!({ "error": { "message": "the engine fell over" } });
            }
            let mut ids: Vec<String> = Vec::new();
            for (id, _) in &entries {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
            let unjudged = entries.iter().filter(|(id, _)| self.uncompared.contains(&id.as_str())).count();
            json!({
                "findings": [{ "function": "Decide", "fails": "MOVENG_FIRE_MISSING", "message": "`Decide` is no longer declared in this file", "target": { "at": [1, 1] }, "runs": ids }],
                "compared": 1,
                "unjudged": unjudged,
                "skipped": 0,
            })
        }
    }

    fn movement_file(name: &str, source: &str) -> MovementFile {
        MovementFile { name: name.into(), path: PathBuf::from(format!("/p/movements/{name}.mvt")), source: source.into(), version: None }
    }

    fn compared(store: &Fake, engine: &Engine, files: &[MovementFile]) -> Report {
        compare(store, "the fake store", (Path::new("/p/movements"), files, &json!({})), &mut |request| engine.answer(request))
    }

    fn only_file() -> Vec<MovementFile> {
        vec![movement_file("main", "function Other() {}\n")]
    }

    #[test]
    fn a_hundred_and_twenty_states_are_asked_a_page_at_a_time() {
        let store = Fake::crowd(40, "main");
        let engine = Engine::default();
        let report = compared(&store, &engine, &only_file());
        assert_eq!(report.stopped, None);
        let sizes: Vec<usize> = engine.requests.borrow().iter().map(Vec::len).collect();
        assert_eq!(sizes, vec![50, 50, 20]);
        let cursors = store.cursors.borrow().clone();
        let last_of = |n: usize| Some((store.states[n].run_id.clone(), store.states[n].address.clone()));
        // The 120th state is the page's last, so the short third page ends it
        // without a fourth call.
        assert_eq!(cursors, vec![None, last_of(49), last_of(99)]);
        assert_eq!(cursors.len(), 3);
    }

    #[test]
    fn a_full_last_page_is_followed_by_an_empty_one() {
        let mut store = Fake::default();
        for n in 0..50 {
            store = store.with_run(&format!("r{n:03}"), "main", input_of(FIRING), &["a0"]);
        }
        let engine = Engine::default();
        compared(&store, &engine, &only_file());
        assert_eq!(engine.requests.borrow().len(), 1);
        assert_eq!(store.cursors.borrow().len(), 2);
    }

    #[test]
    fn one_finding_across_pages_is_one_warning_with_every_run() {
        let store = Fake::crowd(40, "main");
        let report = compared(&store, &Engine::default(), &only_file());
        assert_eq!(report.warnings.len(), 1);
        let warning = &report.warnings[0];
        assert_eq!(warning.runs.len(), 40);
        assert_eq!(warning.fails.as_deref(), Some("MOVENG_FIRE_MISSING"));
        assert_eq!(warning.path, PathBuf::from("/p/movements/main.mvt"));
        assert_eq!(
            warning.diagnostic.message,
            "40 waiting runs may fail at `fire Decide`: `Decide` is no longer declared in this file (runs r000, r001, r002 and 37 more)"
        );
    }

    #[test]
    fn a_run_waiting_at_several_places_is_counted_once() {
        // r016 waits at three places, the last of them on the second page.
        let store = Fake::crowd(40, "main");
        let report = compared(&store, &Engine::default(), &only_file());
        let runs = &report.warnings[0].runs;
        assert_eq!(runs.iter().filter(|r| r.as_str() == "r016").count(), 1);
        assert_eq!(runs.len(), 40);
        assert_eq!(store.states.iter().filter(|s| s.run_id == "r016").count(), 3);
    }

    #[test]
    fn a_store_that_does_not_list_waiting_runs_says_so_once() {
        let store = Fake { unlisted: true, ..Fake::crowd(2, "main") };
        let engine = Engine::default();
        let report = compared(&store, &engine, &only_file());
        assert!(report.warnings.is_empty());
        assert_eq!(report.stopped.as_deref(), Some("the fake store does not list waiting runs"));
        assert!(engine.requests.borrow().is_empty());
    }

    #[test]
    fn a_first_page_that_errors_leaves_no_warning_and_says_why() {
        let store = Fake { failing_page: Some(0), ..Fake::crowd(40, "main") };
        let report = compared(&store, &Engine::default(), &only_file());
        assert!(report.warnings.is_empty());
        assert_eq!(report.stopped.as_deref(), Some("the fake store: the connection was lost"));
    }

    #[test]
    fn a_later_page_that_errors_keeps_what_the_earlier_pages_found() {
        let store = Fake { failing_page: Some(1), ..Fake::crowd(40, "main") };
        let report = compared(&store, &Engine::default(), &only_file());
        assert_eq!(report.stopped.as_deref(), Some("the fake store: the connection was lost"));
        assert_eq!(report.warnings.len(), 1);
        // The first page's 50 states reach runs r000 to r016.
        assert_eq!(report.warnings[0].runs.len(), 17);
    }

    #[test]
    fn an_engine_that_errors_on_a_later_page_also_keeps_the_earlier_findings() {
        let store = Fake::crowd(40, "main");
        let engine = Engine { failing_call: Some(1), ..Engine::default() };
        let report = compared(&store, &engine, &only_file());
        assert_eq!(report.stopped.as_deref(), Some("the waiting runs could not be compared: the engine fell over"));
        assert_eq!(report.warnings.len(), 1);
    }

    #[test]
    fn uncompared_fires_are_counted_by_run_not_by_place_or_page() {
        // r016 waits at three places across two pages and r001 at three on one.
        let store = Fake::crowd(40, "main");
        let engine = Engine { uncompared: vec!["r001", "r016"], ..Engine::default() };
        let report = compared(&store, &engine, &only_file());
        let uncompared: Vec<_> = report.warnings.iter().filter(|w| w.diagnostic.code == WAITING_UNCOMPARED).collect();
        assert_eq!(uncompared.len(), 1);
        let warning = uncompared[0];
        assert_eq!(
            warning.diagnostic.message,
            "fires of 2 waiting runs could not be compared with the current text: the saved text or state could not be read, or the types involved could not be compared between the two texts; those fires are neither cleared nor reported"
        );
        assert_eq!(warning.path, PathBuf::from("/p/movements/main.mvt"));
        assert_eq!((warning.diagnostic.line, warning.diagnostic.column), (1, 1));
        assert_eq!(warning.diagnostic.severity, "warning");
        assert_eq!(warning.runs, vec!["r001".to_string(), "r016".to_string()]);
        assert_eq!(warning.fails, None);
    }

    #[test]
    fn one_uncompared_run_is_worded_in_the_singular_and_nothing_is_said_without_one() {
        let store = Fake::crowd(2, "main");
        let one = compared(&store, &Engine { uncompared: vec!["r000"], ..Engine::default() }, &only_file());
        assert!(one.warnings.iter().any(|w| w.diagnostic.message.starts_with("fires of 1 waiting run could not be compared")));
        let none = compared(&store, &Engine::default(), &only_file());
        assert!(none.warnings.iter().all(|w| w.diagnostic.code != WAITING_UNCOMPARED));
    }

    #[test]
    fn each_run_is_asked_against_its_own_files_current_text_and_files_are_not_merged() {
        let store = Fake::default().with_run("ra", "a", input_of(FIRING), &["s"]).with_run("rb", "b", input_of(FIRING), &["s"]);
        let files = vec![movement_file("a", "function A() {}\n"), movement_file("b", "function B() {}\n")];
        let engine = Engine::default();
        let report = compared(&store, &engine, &files);
        assert_eq!(*engine.requests.borrow(), vec![vec![("ra".to_string(), Some("function A() {}\n".to_string())), ("rb".to_string(), Some("function B() {}\n".to_string()))]]);
        let at: Vec<_> = report.warnings.iter().map(|w| (w.path.clone(), w.runs.clone())).collect();
        assert_eq!(at, vec![(PathBuf::from("/p/movements/a.mvt"), vec!["ra".to_string()]), (PathBuf::from("/p/movements/b.mvt"), vec!["rb".to_string()])]);
    }

    #[test]
    fn a_run_of_a_file_the_project_no_longer_has_is_asked_with_no_text() {
        let store = Fake::default().with_run("ra", "gone", input_of(FIRING), &["s"]);
        let engine = Engine::default();
        let report = compared(&store, &engine, &only_file());
        assert_eq!(engine.requests.borrow()[0], vec![("ra".to_string(), None)]);
        assert_eq!(report.warnings[0].path, PathBuf::from("/p/movements/gone.mvt"));
    }

    #[test]
    fn dry_runs_and_texts_that_cannot_fire_are_not_sent() {
        let store = Fake::default()
            .with_run("dry", "main", json!({ "source": FIRING, "dryRun": true }).to_string(), &["s"])
            .with_run("plain", "main", input_of("function main() {\n  await sleep(1s)\n}\n"), &["s"])
            .with_run("firing", "main", input_of(FIRING), &["s"])
            .with_run("importing", "main", input_of("import \"lib/decide\"\n"), &["s"]);
        let engine = Engine::default();
        compared(&store, &engine, &only_file());
        let sent: Vec<String> = engine.requests.borrow().iter().flatten().map(|(id, _)| id.clone()).collect();
        assert_eq!(sent, vec!["firing".to_string(), "importing".to_string()]);
    }

    #[test]
    fn nothing_waiting_asks_the_engine_nothing() {
        let engine = Engine::default();
        let report = compared(&Fake::default(), &engine, &only_file());
        assert!(report.warnings.is_empty() && report.stopped.is_none());
        assert!(engine.requests.borrow().is_empty());
    }

    /// A state file of this release, and its path.
    fn state_file() -> (rusqlite::Connection, PathBuf) {
        let dir = std::env::temp_dir().join(format!("lf-waiting-report-{}", crate::store::uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.db");
        crate::store::Store::open(&path).unwrap();
        (rusqlite::Connection::open(&path).unwrap(), path)
    }

    fn schema_of(db: &rusqlite::Connection) -> (Vec<(String, Option<String>)>, i64) {
        let rows = db
            .prepare("select name, sql from sqlite_master order by name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        (rows, db.query_row("pragma user_version", [], |r| r.get(0)).unwrap())
    }

    fn read_state_file(path: &Path) -> Report {
        let files = only_file();
        report_of(&StoreSpec::Sqlite(path.to_path_buf()), (Path::new("/p/movements"), &files, &json!({})), &mut |_| json!({}))
    }

    #[test]
    fn a_check_leaves_an_older_shaped_state_file_as_it_found_it() {
        let (db, path) = state_file();
        // What `Store::open` would add back.
        db.execute_batch("drop index run_delivery; drop index run_fired_by;").unwrap();
        let before = schema_of(&db);
        let report = read_state_file(&path);
        assert_eq!(report.stopped, None);
        assert_eq!(schema_of(&db), before);
    }

    #[test]
    fn a_check_keeps_the_work_rows_an_open_would_delete() {
        let (db, path) = state_file();
        db.execute(
            "insert into work (kind, key, payload, due_at) values ('fire_callback', 'k', '{}', '2026-01-01T00:00:00.000Z')",
            [],
        )
        .unwrap();
        assert_eq!(read_state_file(&path).stopped, None);
        let kept: i64 = db.query_row("select count(*) from work where kind = 'fire_callback'", [], |r| r.get(0)).unwrap();
        assert_eq!(kept, 1);
    }

    #[test]
    fn a_state_file_missing_a_table_the_report_reads_is_from_another_release() {
        let (db, path) = state_file();
        db.execute_batch("drop table leaf;").unwrap();
        let report = read_state_file(&path);
        assert_eq!(
            report.stopped,
            Some(format!(
                "the state file {} is from another release of listen-fire: if it is older, any command that opens it (such as `listen-fire runs list`) brings it up to date; if it is newer, use the release that wrote it",
                path.display()
            ))
        );
        assert!(report.warnings.is_empty());
    }

    /// One parked run of `FIRING` in the state file, written as 0.16.5 did.
    fn park_a_run_in(db: &rusqlite::Connection, id: &str, state: &str) {
        db.execute(
            "insert into run (id, file, movement, status, started_at, input) values (?, 'main', 'main', 'parked', '2026-01-01T00:00:00.000Z', ?)",
            rusqlite::params![id, input_of(FIRING)],
        )
        .unwrap();
        db.execute("insert into leaf (run_id, address, reason, status, state) values (?, 'a', 'limit', 'parked', ?)", rusqlite::params![id, state]).unwrap();
    }

    #[test]
    fn a_state_file_from_before_runs_were_fired_is_compared_not_skipped() {
        let (db, path) = state_file();
        park_a_run_in(&db, "r1", "{}");
        // The file as 0.16.5 left it: no `fired_by` column and no index on it.
        db.execute_batch("drop index run_fired_by; alter table run drop column fired_by;").unwrap();
        let files = only_file();
        let engine = Engine::default();
        let report = report_of(&StoreSpec::Sqlite(path.clone()), (Path::new("/p/movements"), &files, &json!({})), &mut |request| engine.answer(request));
        assert_eq!(report.stopped, None);
        assert_eq!(*engine.requests.borrow(), vec![vec![("r1".to_string(), Some("function Other() {}\n".to_string()))]]);
        assert_eq!(report.warnings.len(), 1);
    }

    #[test]
    fn a_malformed_saved_state_leaves_that_run_uncompared_and_the_page_goes_on() {
        let store = Fake { states: vec![parked("r1", "a"), ParkedState { run_id: "r2".into(), address: "a".into(), state: Js::Null }], ..Fake::default() }
            .with_run("r1", "main", input_of(FIRING), &[])
            .with_run("r2", "main", input_of(FIRING), &[]);
        let engine = Engine::default();
        let report = compared(&store, &engine, &only_file());
        assert_eq!(report.stopped, None);
        assert_eq!(*engine.requests.borrow(), vec![vec![("r1".to_string(), Some("function Other() {}\n".to_string()))]]);
        let uncompared: Vec<_> = report.warnings.iter().filter(|w| w.diagnostic.code == WAITING_UNCOMPARED).collect();
        assert_eq!(uncompared.len(), 1);
        assert_eq!(uncompared[0].runs, vec!["r2".to_string()]);
        assert!(report.warnings.iter().any(|w| w.diagnostic.code == WAITING_FIRE && w.runs == vec!["r1".to_string()]));
    }

    #[test]
    fn a_file_that_is_not_a_database_is_said_so_without_a_panic() {
        let (_db, path) = state_file();
        let other = path.with_file_name("not.db");
        std::fs::write(&other, "this is not a database, only text, and long enough to be a header ".repeat(80)).unwrap();
        let why = read_state_file(&other).stopped.unwrap();
        assert!(why.contains("not a database"), "{why}");
    }
}
