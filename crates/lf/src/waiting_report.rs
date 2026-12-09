//! What `listen-fire check` says about the runs that are waiting: a parked run
//! that later reaches a `fire` starts a run of that function on the project's
//! text as it is then, so a function gone or no longer taking what the run
//! holds fails the fire. The comparison is the engine's (`waiting_fires`);
//! this reads the waiting runs out of the project's store, hands them over a
//! page at a time and words what comes back as warnings.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use serde_json::{Value as Json, json};

use crate::backend::{RunHostStore, StoreSpec, open_store};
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

/// What the report found: its warnings, or why it could not be made.
pub struct Report {
    pub warnings: Vec<WaitingDiagnostic>,
}

/// The report for `files` (the project's text now) and `catalog`, from the
/// store `spec` names. A store that does not exist is never created: no run
/// waits in it. `Err` says why the waiting runs were not compared.
pub fn report(project: &Project, spec: &Result<StoreSpec, String>, files: &[MovementFile], catalog: &Js) -> Result<Report, String> {
    let spec = spec.as_ref().map_err(String::clone)?;
    if let StoreSpec::Sqlite(path) = spec {
        if !path.exists() {
            return Ok(Report { warnings: Vec::new() });
        }
    }
    let store = open_store(spec)?;
    let catalog: Json = serde_json::from_str(&catalog.to_json()).map_err(|e| format!("the catalog does not read: {e}"))?;
    let mut reading = Reading { store: store.as_ref(), runs: HashMap::new(), sources: HashMap::new() };
    let mut merged = Merged::default();
    let mut after: Option<(String, String)> = None;
    loop {
        let cursor = after.as_ref().map(|(run, address)| (run.as_str(), address.as_str()));
        let page = match store.parked_states(cursor, PAGE).map_err(|e| format!("{}: {e}", spec.display()))? {
            Some(page) => page,
            None => return Err(format!("{} does not list waiting runs", spec.display())),
        };
        let Some(last) = page.last() else { break };
        after = Some((last.run_id.clone(), last.address.clone()));
        let full = page.len() as i64 >= PAGE;
        let mut asked = Vec::new();
        let mut files_of = HashMap::new();
        for parked in &page {
            let Some(run) = reading.run(&parked.run_id)? else { continue };
            let own = files.iter().find(|f| f.name == run.file).map(|f| f.source.clone());
            let libraries = reading.libraries(&parked.state);
            let state = wire_state(&parked.state);
            asked.push(json!({
                "id": parked.run_id,
                "source": run.source,
                "movementName": run.movement_name,
                "libraries": libraries,
                "state": state,
                "own": own,
            }));
            files_of.insert(parked.run_id.clone(), run.file.clone());
        }
        if !asked.is_empty() {
            let request = json!({ "catalog": catalog, "runs": asked });
            let answer = movement_engine::with_room(|| movement_engine::waiting_fires::waiting_fires(&request));
            if let Some(error) = answer.pointer("/error/message").and_then(Json::as_str) {
                return Err(format!("the waiting runs could not be compared: {error}"));
            }
            merged.add(&answer, &files_of);
        }
        if !full {
            break;
        }
    }
    Ok(Report { warnings: merged.warnings(project, files) })
}

/// A run the report looks at: its file as the project names it, its saved
/// root text and the function it was asked to run.
struct RunFile {
    file: String,
    source: String,
    movement_name: Option<String>,
}

struct Reading<'s> {
    store: &'s dyn RunHostStore,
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
        let Some(row) = self.store.run(id).map_err(|e| e.to_string())? else { return Ok(None) };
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

    /// The library texts a parked state pins, as a resume reads them: its text
    /// or the text kept under its hash. One that cannot be read is left out,
    /// and the engine counts the state as one it could not compare.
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
        let read = self.store.get_source(self.store.tenant(), hash).ok().flatten();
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
struct Merged {
    findings: BTreeMap<Key, BTreeSet<String>>,
    unjudged: u64,
}

impl Merged {
    fn add(&mut self, answer: &Json, run_files: &HashMap<String, String>) {
        self.unjudged += answer.get("unjudged").and_then(Json::as_u64).unwrap_or(0);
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

    fn warnings(&self, project: &Project, files: &[MovementFile]) -> Vec<WaitingDiagnostic> {
        let path_of = |name: &str| files.iter().find(|f| f.name == name).map_or_else(|| project.movements_dir.join(format!("{name}.mvt")), |f| f.path.clone());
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
                    },
                    runs: runs.iter().cloned().collect(),
                    fails: Some(key.fails.clone()),
                }
            })
            .collect();
        warnings.sort_by(|a, b| (&a.path, a.diagnostic.line, a.diagnostic.column).cmp(&(&b.path, b.diagnostic.line, b.diagnostic.column)));
        if self.unjudged > 0 {
            let anchor = files.first().map_or_else(|| project.movements_dir.clone(), |f| f.path.clone());
            warnings.push(WaitingDiagnostic {
                path: anchor,
                diagnostic: FileDiagnostic {
                    line: 1,
                    column: 1,
                    end_line: 1,
                    end_column: 1,
                    code: WAITING_UNCOMPARED.into(),
                    message: format!("{} fire(s) of waiting runs could not be compared with the current text", self.unjudged),
                    severity: "warning",
                    fix: None,
                },
                runs: Vec::new(),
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
}
