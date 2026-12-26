//! `--json`: the machine-readable form of the commands an agent inspects or
//! drives. One document per command, in the shapes docs/lf-json.md fixes;
//! the human output is untouched. A failure is `{"error": "…"}` (main.rs).

use std::io::Write;
use std::path::PathBuf;

use crate::backend::RunHostStore;
use crate::check::FileDiagnostic;
use movement_checker::functions::FunctionFacts;
use crate::installed::{Finding, Severity as InstalledSeverity, LOCK_FILE};
use crate::waiting_report::WaitingDiagnostic;
use crate::json::{Js, Obj};
use crate::obj;
use crate::runs::{Fired, RerunRefused, RunOutcome};
use crate::secrets::MissingCredential;
use crate::segment::WriteOutcome;
use crate::store::{DeliveryRow, RunRow};
use crate::store_wire::Wire;
use crate::waits::{Stranded, StrandedOf};

/// Write the document as one line, and pass the exit code through.
pub fn emit(out: &mut impl Write, doc: &Js, code: i32) -> Result<i32, String> {
    writeln!(out, "{}", doc.to_json()).map_err(|e| e.to_string())?;
    Ok(code)
}

fn num(n: impl Into<serde_json::Number>) -> Js {
    Js::Num(n.into())
}

fn opt(text: Option<&str>) -> Js {
    text.map_or(Js::Null, Js::str)
}

// ── check ───────────────────────────────────────────────────────────────────

fn diagnostic(file: &str, d: &FileDiagnostic) -> Js {
    let span = obj! { "line" => num(d.line as u64), "column" => num(d.column as u64), "endLine" => num(d.end_line as u64), "endColumn" => num(d.end_column as u64) };
    let mut found = obj! {
        "code" => Js::str(&d.code),
        "severity" => Js::str(d.severity),
        "file" => Js::str(file),
        "span" => Js::Obj(span),
        "message" => Js::str(&d.message),
        "fixes" => Js::Arr(d.fix.iter().cloned().collect()),
    };
    if let Some(hint) = &d.hint {
        found.insert("hint".to_string(), Js::str(hint));
    }
    Js::Obj(found)
}

fn missing_diagnostic(m: &MissingCredential) -> Js {
    let span = obj! { "line" => num(m.line as u64), "column" => num(m.column as u64), "endLine" => num(m.line as u64), "endColumn" => num(m.column as u64) };
    Js::Obj(obj! {
        "code" => Js::str("MISSING_CREDENTIAL"),
        "severity" => Js::str("error"),
        "file" => Js::str(m.file.display().to_string()),
        "span" => Js::Obj(span),
        "message" => Js::str(&m.message),
        "fixes" => Js::Arr(Vec::new()),
    })
}

/// What a check found besides its files' diagnostics.
pub struct Found<'a> {
    /// The project's folder, whose `lf.lock` the installed findings are filed under.
    pub project_root: &'a std::path::Path,
    pub missing: &'a [MissingCredential],
    pub installed: &'a [Finding],
    /// Built in parts whose settings a run would refuse, filed under `lf.yaml`, whose `core:` fills them.
    pub parts: &'a [crate::installed::Refusal],
    /// Secrets entries a run does not read, filed under `lf.yaml` as warnings: they do not fail the check.
    pub unread: &'a [crate::installed::Refusal],
    pub waiting: &'a [WaitingDiagnostic],
}

/// A problem with the installed modules, filed under `lf.lock` because that is what they are checked against.
fn installed_diagnostic(project_root: &std::path::Path, f: &Finding) -> Js {
    let span = obj! { "line" => num(1), "column" => num(1), "endLine" => num(1), "endColumn" => num(1) };
    Js::Obj(obj! {
        "code" => Js::str(f.refusal.code),
        "severity" => Js::str(match f.severity {
            InstalledSeverity::Error => "error",
            InstalledSeverity::Warning => "warning",
        }),
        "file" => Js::str(project_root.join(LOCK_FILE).display().to_string()),
        "span" => Js::Obj(span),
        "message" => Js::str(&f.refusal.message),
        "fixes" => Js::Arr(Vec::new()),
    })
}

fn part_diagnostic(project_root: &std::path::Path, refusal: &crate::installed::Refusal, severity: &str) -> Js {
    let span = obj! { "line" => num(1), "column" => num(1), "endLine" => num(1), "endColumn" => num(1) };
    Js::Obj(obj! {
        "code" => Js::str(refusal.code),
        "severity" => Js::str(severity),
        "file" => Js::str(project_root.join("lf.yaml").display().to_string()),
        "span" => Js::Obj(span),
        "message" => Js::str(&refusal.message),
        "fixes" => Js::Arr(Vec::new()),
    })
}

/// A warning of the waiting runs' report: an ordinary diagnostic that also
/// carries the runs it holds for and, for a fire, how it fails.
fn waiting_diagnostic(w: &WaitingDiagnostic) -> Js {
    let Js::Obj(mut shown) = diagnostic(&w.path.display().to_string(), &w.diagnostic) else { unreachable!("a diagnostic is an object") };
    if !w.runs.is_empty() {
        shown.insert("runs".into(), Js::strings(&w.runs));
    }
    if let Some(fails) = &w.fails {
        shown.insert("fails".into(), Js::str(fails));
    }
    Js::Obj(shown)
}

/// A function of the list `check --functions` asks for: the check answer's entry, and the file it is in.
fn function_entry(path: &std::path::Path, f: &FunctionFacts) -> Js {
    let Js::Obj(mut shown) = Js::parse(serde_json::to_string(f).expect("a function entry serialises").as_bytes()).expect("a serialised entry parses") else { unreachable!("a function entry is an object") };
    shown.insert("file".into(), Js::str(&path.display().to_string()));
    Js::Obj(shown)
}

/// `functions` is present when the check was asked for the list: then the document has a top level `functions` array, of the files that were listed,
/// and `unlistedFiles`, each file whose functions are not listed because it has an error (`None`), its path written as a diagnostic's `file`.
pub fn check_doc(files: &[(PathBuf, Vec<FileDiagnostic>)], functions: Option<&[(PathBuf, Option<Vec<FunctionFacts>>)]>, found: Found<'_>) -> Js {
    let mut diagnostics: Vec<Js> = found.installed.iter().map(|f| installed_diagnostic(found.project_root, f)).collect();
    diagnostics.extend(found.parts.iter().map(|refusal| part_diagnostic(found.project_root, refusal, "error")));
    diagnostics.extend(found.unread.iter().map(|refusal| part_diagnostic(found.project_root, refusal, "warning")));
    diagnostics.extend(found.missing.iter().map(missing_diagnostic));
    for (path, found) in files {
        diagnostics.extend(found.iter().map(|d| diagnostic(&path.display().to_string(), d)));
    }
    diagnostics.extend(found.waiting.iter().map(waiting_diagnostic));
    let errors = diagnostics.iter().filter(|d| d.get("severity").and_then(Js::as_str) == Some("error")).count();
    let mut doc = obj! {
        "ok" => Js::Bool(errors == 0),
        "files" => num(files.len() as u64),
        "errors" => num(errors as u64),
        "diagnostics" => Js::Arr(diagnostics),
    };
    if let Some(listed) = functions {
        let entries = listed.iter().filter_map(|(path, list)| list.as_ref().map(|list| (path, list))).flat_map(|(path, list)| list.iter().map(move |f| function_entry(path, f)));
        doc.insert("functions".into(), Js::Arr(entries.collect()));
        let unlisted = listed.iter().filter(|(_, list)| list.is_none()).map(|(path, _)| Js::str(&path.display().to_string()));
        doc.insert("unlistedFiles".into(), Js::Arr(unlisted.collect()));
    }
    Js::Obj(doc)
}

/// `catalog` when the project's files name credentials the secrets lack.
pub fn missing_doc(missing: &[MissingCredential]) -> Js {
    Js::Obj(obj! { "error" => Js::str("credentials the movement files name are missing"), "missingCredentials" => Js::Arr(missing.iter().map(missing_diagnostic).collect()) })
}

// ── run, resume, call, cancel ───────────────────────────────────────────────

pub fn outcome(o: &RunOutcome) -> Js {
    let mut shown = obj! {
        "runId" => Js::str(&o.run_id),
        "file" => Js::str(&o.file),
        "movement" => Js::str(&o.movement),
        "entry" => Js::str(o.entry),
        "status" => Js::str(&o.status),
        "writes" => num(o.writes.len() as u64),
        "writeRecords" => Js::Arr(o.writes.clone()),
        "dryRunWrites" => o.captured.as_ref().map_or(Js::Null, |writes| Js::Arr(writes.clone())),
        "traceEntries" => num(o.trace_entries),
        "error" => opt(o.error.as_deref()),
        "writeFailed" => opt(o.write_failed.map(WriteOutcome::json_name)),
        "returned" => o.returned.clone().unwrap_or(Js::Null),
    };
    // Present only for a run that failed on a refusal nothing handled, so no other run's JSON changes.
    if let Some(refused) = &o.write_refused {
        shown.insert("writeRefused".into(), refused.js());
    }
    Js::Obj(shown)
}

fn ok_of(outcomes: &[RunOutcome]) -> bool {
    !outcomes.iter().any(|o| o.status == "failed")
}

/// The runs a `run`, `resume` or `call` came to; `redelivered` the events seen before.
pub fn runs_doc(outcomes: &[RunOutcome], redelivered: &[String]) -> Js {
    Js::Obj(obj! {
        "ok" => Js::Bool(ok_of(outcomes)),
        "runs" => Js::Arr(outcomes.iter().map(outcome).collect()),
        "redelivered" => Js::strings(redelivered),
    })
}

pub fn fired_doc(fired: &Fired) -> Js {
    runs_doc(&fired.outcomes, &fired.redelivered)
}

pub fn exit_of(outcomes: &[RunOutcome]) -> i32 {
    if ok_of(outcomes) { 0 } else { 1 }
}

/// `runs rerun`: the attempt the run ran as, and what it came to.
pub fn rerun_doc(attempt: i64, outcome: &RunOutcome) -> Js {
    let mut doc = match runs_doc(std::slice::from_ref(outcome), &[]) {
        Js::Obj(doc) => doc,
        _ => unreachable!("runs_doc is an object"),
    };
    doc.insert("attempt".into(), num(attempt));
    Js::Obj(doc)
}

/// `runs rerun` refused: why (`notFailed`, `busy`, `committedWrites` or `writeMayHaveApplied`),
/// the latest attempt's status and number, the writes it committed and the
/// runs the run fired.
pub fn rerun_refused_doc(run_id: &str, refused: &RerunRefused) -> Js {
    let (status, attempt, writes, fired) = match refused {
        RerunRefused::NotFailed { status, attempt } => (Js::str(status), num(*attempt), Js::Null, Js::Null),
        RerunRefused::Busy => (Js::Null, Js::Null, Js::Null, Js::Null),
        RerunRefused::CommittedWrites { attempt, writes, fired } => (Js::str("failed"), num(*attempt), Js::Arr(writes.clone()), Js::strings(fired.clone())),
        RerunRefused::WriteMayHaveApplied { attempt } => (Js::str("failed"), num(*attempt), Js::Null, Js::Null),
    };
    Js::Obj(obj! {
        "ok" => Js::Bool(false),
        "runId" => Js::str(run_id),
        "refused" => Js::str(refused.kind()),
        "error" => Js::str(refused.message(run_id)),
        "status" => status,
        "attempt" => attempt,
        "committedWrites" => writes,
        "firedRuns" => fired,
    })
}

/// `cancel`: `result` is cancelled or cancelRequested.
pub fn cancel_doc(run_id: &str, result: &str) -> Js {
    Js::Obj(obj! { "ok" => Js::Bool(true), "runId" => Js::str(run_id), "result" => Js::str(result) })
}

/// One run of a `cancel --fired` tree and what came of it.
pub struct TreeResult<'a> {
    pub run_id: &'a str,
    /// `cancelled`, `cancelRequested`, the status a run that had ended was
    /// left in, or `error`.
    pub result: String,
    /// Why it could not be cancelled, or why the runs it fired could not be
    /// listed (beside any `result`), or both.
    pub error: Option<String>,
}

/// `cancel --fired`: the run asked for, and each run of its tree with what
/// came of it. `ok` is false when a run of the tree could not be cancelled.
pub fn cancel_tree_doc(run_id: &str, results: &[TreeResult<'_>]) -> Js {
    let fired = results.iter().map(|r| {
        let mut entry = obj! { "runId" => Js::str(r.run_id), "result" => Js::str(&r.result) };
        if let Some(error) = &r.error {
            entry.insert("error".into(), Js::str(error));
        }
        Js::Obj(entry)
    });
    let ok = results.iter().all(|r| r.error.is_none());
    Js::Obj(obj! { "ok" => Js::Bool(ok), "runId" => Js::str(run_id), "fired" => Js::Arr(fired.collect()) })
}

// ── runs, runs show ─────────────────────────────────────────────────────────

fn parsed(text: Option<&str>) -> Js {
    text.and_then(|t| Js::parse(t.as_bytes()).ok()).unwrap_or(Js::Null)
}

fn row_summary(run: &RunRow) -> Obj {
    obj! {
        "runId" => Js::str(&run.id),
        "file" => Js::str(&run.file),
        "movement" => Js::str(&run.movement),
        "status" => Js::str(&run.status),
        "startedAt" => Js::str(&run.started_at),
        "finishedAt" => opt(run.finished_at.as_deref()),
        "attempt" => num(run.attempt),
    }
}

/// Every attempt of the run, the latest (the run's own row) last.
fn attempts(run: &RunRow) -> Js {
    let shown = |attempt: &Js| {
        let outcome = attempt.get("outcome").cloned().unwrap_or(Js::Null);
        let field = |key: &str| outcome.get(key).cloned().unwrap_or(Js::Null);
        let mut shown = obj! {
            "attempt" => attempt.get("attempt").cloned().unwrap_or(Js::Null),
            "status" => attempt.get("status").cloned().unwrap_or(Js::Null),
            "startedAt" => attempt.get("startedAt").cloned().unwrap_or(Js::Null),
            "finishedAt" => attempt.get("finishedAt").cloned().unwrap_or(Js::Null),
            "writes" => field("writes"),
            "writeRecords" => field("writeRecords"),
            "error" => field("error"),
            "writeFailed" => field("writeFailed"),
        };
        if let Some(refused) = outcome.get("writeRefused") {
            shown.insert("writeRefused".into(), refused.clone());
        }
        Js::Obj(shown)
    };
    let latest = crate::store::kept_attempt(run);
    Js::Arr(run.attempts.iter().chain(std::iter::once(&latest)).map(shown).collect())
}

/// `runs`: each run, `stranded` when it is parked on a wait whose record
/// was deleted.
pub fn runs_list_doc(store: &dyn RunHostStore, rows: &[RunRow]) -> Result<Js, String> {
    let shown = rows
        .iter()
        .map(|run| {
            let mut shown = row_summary(run);
            shown.insert("stranded".into(), Js::Bool(is_stranded(store, run)?));
            Ok(Js::Obj(shown))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Js::Obj(obj! { "runs" => Js::Arr(shown) }))
}

/// The run's waits whose record was deleted and that are still parked:
/// what it waits on in vain (docs/contracts/stranded-waits.md).
fn stranded_now(store: &dyn RunHostStore, run_id: &str) -> Result<Vec<Stranded>, String> {
    let stranded = store.stranded_waits(&StrandedOf::Run(run_id)).map_err(|e| e.to_string())?;
    Ok(stranded.into_iter().filter(|wait| wait.parked).collect())
}

/// Whether the run is parked on a wait whose record was deleted, so `runs`
/// says `parked (stranded)`.
pub fn is_stranded(store: &dyn RunHostStore, run: &RunRow) -> Result<bool, String> {
    Ok(run.status == "parked" && !stranded_now(store, &run.id)?.is_empty())
}

/// One stranded wait, as `runs show` says it.
fn stranded_says(wait: &Stranded) -> String {
    let (edge, adapter) = (&wait.edge, &wait.adapter_type);
    match &wait.key {
        Some(key) => format!("waiting on {edge} of {adapter} {key} — its record was deleted, so nothing will arrive; a race with a sleep is the way out"),
        None => format!("waiting on {edge} of {adapter} — its record was deleted before the wait opened, so nothing will arrive; a race with a sleep is the way out"),
    }
}

/// The runs a run fired, as `runs show` lists them.
pub struct FiredRuns {
    list: Js,
    /// Why the list could not be read; `list` is empty then.
    error: Option<String>,
}

impl FiredRuns {
    pub fn put_in(self, shown: &mut Obj) {
        shown.insert("fired".into(), self.list);
        if let Some(error) = self.error {
            shown.insert("firedError".into(), Js::Str(error));
        }
    }
}

/// The runs fired, oldest first, each with the function it runs. A show is
/// most needed when the data is odd, so a child whose row cannot be read is
/// listed with no function and a list that cannot be read is said so, and
/// neither fails the show.
pub fn fired_runs(store: &dyn RunHostStore, listed: Result<Vec<String>, String>) -> FiredRuns {
    let children = match listed {
        Ok(children) => children,
        Err(error) => return FiredRuns { list: Js::Arr(Vec::new()), error: Some(error) },
    };
    let list = children.iter().map(|child| {
        let function = match store.run(child) {
            Ok(Some(row)) => parsed(Some(&row.input)).get("movementName").cloned().unwrap_or_else(|| Js::str(&row.movement)),
            Ok(None) | Err(_) => Js::Null,
        };
        Js::Obj(obj! { "run" => Js::str(child), "function" => function })
    });
    FiredRuns { list: Js::Arr(list.collect()), error: None }
}

/// One run: its status, event, trace, write count, cost and what it is parked on.
pub fn run_show_doc(store: &dyn RunHostStore, run_id: &str) -> Result<Js, String> {
    let io = |e: crate::store::StoreError| e.to_string();
    let run = store.run(run_id).map_err(io)?.ok_or_else(|| format!("no run {run_id}"))?;
    let facts = parsed(Some(&run.input));
    let outcome = parsed(run.outcome.as_deref());
    let trace = store.trace_entries(run_id).map_err(io)?;
    let parked = store.leaves(run_id, true, None, None).map_err(io)?;
    let cancel = store.cancel_request(run_id).map_err(io)?;
    let mut shown = row_summary(&run);
    shown.insert("deliveryId".into(), opt(run.delivery_id.as_deref()));
    shown.insert("firedAt".into(), facts.get("firedAt").cloned().unwrap_or(Js::Null));
    shown.insert("seed".into(), facts.get("seed").cloned().unwrap_or(Js::Null));
    shown.insert("languageVersion".into(), facts.get("languageVersion").cloned().unwrap_or(Js::Null));
    shown.insert("event".into(), facts.get("event").cloned().unwrap_or(Js::Null));
    shown.insert("chain".into(), Js::strings(crate::loop_breaker::chain_in(&facts)));
    if let Some(by) = facts.get("firedBy") {
        shown.insert("firedBy".into(), Js::Obj(obj! { "run" => by.get("run").cloned().unwrap_or(Js::Null), "at" => by.get("at").cloned().unwrap_or(Js::Null) }));
    }
    fired_runs(store, store.runs_fired_by(run_id).map_err(|e| e.to_string())).put_in(&mut shown);
    shown.insert("writes".into(), outcome.get("writes").cloned().unwrap_or(Js::Null));
    shown.insert("writeRecords".into(), outcome.get("writeRecords").cloned().unwrap_or(Js::Null));
    shown.insert("error".into(), outcome.get("error").cloned().unwrap_or(Js::Null));
    shown.insert("writeFailed".into(), outcome.get("writeFailed").cloned().unwrap_or(Js::Null));
    if let Some(refused) = outcome.get("writeRefused") {
        shown.insert("writeRefused".into(), refused.clone());
    }
    shown.insert("returned".into(), outcome.get("returned").cloned().unwrap_or(Js::Null));
    shown.insert("outcome".into(), outcome);
    shown.insert("costMicrodollars".into(), serde_json::Number::from_f64(store.run_spent(run_id).map_err(io)?).map_or(Js::Null, Js::Num));
    shown.insert("traceEntries".into(), num(store.trace_len(run_id).map_err(io)?));
    shown.insert("trace".into(), trace.map_or(Js::Null, Js::Arr));
    shown.insert(
        "parked".into(),
        Js::Arr(
            parked
                .iter()
                .map(|leaf| Js::Obj(obj! { "address" => Js::str(&leaf.address), "reason" => Js::str(&leaf.reason), "wakeAt" => opt(leaf.wake_at.as_deref()) }))
                .collect(),
        ),
    );
    let stranded = if run.status == "parked" { stranded_now(store, run_id)? } else { Vec::new() };
    shown.insert(
        "stranded".into(),
        Js::Arr(
            stranded
                .iter()
                .map(|wait| {
                    Js::Obj(obj! {
                        "waitId" => Js::str(&wait.wait_id),
                        "adapterType" => Js::str(&wait.adapter_type),
                        "edge" => Js::str(&wait.edge),
                        "key" => opt(wait.key.as_deref()),
                        "at" => Js::str(&wait.at),
                        "says" => Js::str(stranded_says(wait)),
                    })
                })
                .collect(),
        ),
    );
    shown.insert("attempts".into(), attempts(&run));
    shown.insert("cancelRequested".into(), Js::Bool(cancel.is_some()));
    shown.insert("cancelReason".into(), cancel.flatten().map_or(Js::Null, Js::Str));
    Ok(Js::Obj(obj! { "run" => Js::Obj(shown) }))
}

// ── deliveries ──────────────────────────────────────────────────────────────

/// `deliveries`: each kept delivery with its run ids and statuses, no events.
pub fn deliveries_list_doc(rows: &[DeliveryRow]) -> Js {
    Js::Obj(obj! { "deliveries" => Js::Arr(rows.iter().map(Wire::to_wire).collect()) })
}

/// `deliveries show`: one delivery, with the events it holds and the runs
/// they started, and whether it keeps the request it was received as. The
/// request itself, which is sensitive, only `with_request`.
pub fn delivery_show_doc(row: &DeliveryRow, with_request: bool) -> Js {
    let mut shown = row.to_wire();
    if let Js::Obj(fields) = &mut shown {
        fields.insert("requestKept".into(), Js::Bool(row.request.is_some()));
        if !with_request {
            fields.shift_remove("request");
        }
    }
    Js::Obj(obj! { "delivery" => shown })
}

