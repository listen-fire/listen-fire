//! The shared half of `listen-fire serve` (the listening half is src/listener.rs, behind
//! the `serve` cargo feature): `listen-fire serve`: the inbound doors and the work queue. A provider's delivery at
//! `/api/public/webhook-sync/<provider>/<install>` is verified and read by
//! its external and its events queued, `/hooks/<external>/<install>` being
//! listen-fire's older name for the same door; an external's pushes arrive at
//! `/api/public/adapter/<external>/{emit,wake}` and are queued; a provider's
//! OAuth redirect for `listen-fire credential add --public` arrives at GET
//! `/oauth/callback`; an exposed file is fetched at GET `/files/<id>`. Due
//! work — an emitted event, a parked run's timer, a queued await wake — is
//! drained on a tick, and at once when a door queues some.
//!
//! The server listens before the session opens, so the externals the session
//! starts are told where to push (LF_HOST_URL). Also here: `listen-fire cancel`
//! and `listen-fire run --webhook`, the other ways in, and the word
//! `listen-fire call` is retired with.

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::backend::{RunHostStore, StoreSpec, open_store};
use crate::doors::Webhook;
use crate::runs::{Cancelled, Fired, Session, TreeCancel, TreeStep, cancel_run, cancel_tree};


/// Where this process serves, once `serve` listens: every external started
/// after it is told (LF_HOST_URL).
pub(crate) static HOST_URL: OnceLock<String> = OnceLock::new();

pub fn host_url() -> Option<&'static str> {
    HOST_URL.get().map(String::as_str)
}

/// The token this process's doors take from the externals it starts
/// (LF_HOST_TOKEN), for the models door.
pub(crate) static HOST_TOKEN: OnceLock<String> = OnceLock::new();

pub fn host_token() -> Option<&'static str> {
    HOST_TOKEN.get().map(String::as_str)
}

/// Outside `listen-fire serve` (a plain `listen-fire run`, `resume`, `drain`, …): a loopback
/// listener with the models door alone, so a module can still ask the
/// host for a model call.
pub(crate) static MODELS_DOOR_URL: OnceLock<String> = OnceLock::new();

/// Where the externals this process starts reach its doors (LF_HOST_URL).
pub fn externals_host_url() -> Option<&'static str> {
    host_url().or_else(|| MODELS_DOOR_URL.get().map(String::as_str))
}

/// `listen-fire call`, retired with callbacks at 0.13.
pub const CALL_RETIRED: &str = "listen-fire call is retired in 0.13: a run waits on a form from the @lf/forms adapter, answered by opening or posting to its Url";

// ── The other ways in: listen-fire cancel, listen-fire run --webhook ─────────────────

/// `listen-fire cancel <run-id> [--reason <text>]`. Settling a run starts no segment:
/// no externals, just the store.
pub struct CancelRequest<'a> {
    pub run_id: Option<&'a str>,
    pub reason: Option<&'a str>,
    pub json: bool,
    /// `--fired`: every open run reachable through `fired_by` as well.
    pub fired: bool,
}

pub async fn cancel_command(store: &StoreSpec, request: &CancelRequest<'_>, out: &mut impl Write) -> Result<i32, String> {
    let CancelRequest { run_id, reason, json, fired } = *request;
    let Some(run_id) = run_id else {
        eprintln!("listen-fire cancel needs a run id");
        return Ok(2);
    };
    let store = open_store(store)?;
    if fired {
        return cancel_fired(&*store, run_id, reason, json, out).await;
    }
    let cancelled = cancel_run(&*store, run_id, reason).await?;
    if json {
        return crate::lfjson::emit(out, &crate::lfjson::cancel_doc(run_id, cancel_result(&cancelled)), 0);
    }
    writeln!(out, "{}", cancel_line(run_id, &cancelled)).map_err(|e| e.to_string())?;
    Ok(0)
}

fn cancel_result(cancelled: &Cancelled) -> &'static str {
    match cancelled {
        Cancelled::Now => "cancelled",
        Cancelled::Requested => "cancelRequested",
    }
}

fn cancel_line(run_id: &str, cancelled: &Cancelled) -> String {
    match cancelled {
        Cancelled::Now => format!("run {run_id} cancelled"),
        Cancelled::Requested => format!("run {run_id}: cancel requested; another listen-fire process is stepping it, and it stops at its next statement"),
    }
}

/// `cancel --fired`: a line per run of the tree. With nothing open in it,
/// the same refusal a plain cancel of an ended run gives. When some runs were
/// cancelled and others could not be, every line is printed and the exit
/// status is 1, as `run` exits when a run failed; when none could be
/// cancelled it is an error carrying the lines.
async fn cancel_fired(store: &dyn RunHostStore, run_id: &str, reason: Option<&str>, json: bool, out: &mut impl Write) -> Result<i32, String> {
    let tree = cancel_tree(store, run_id, reason).await;
    let failed = tree.iter().filter(|step| step.failed()).count();
    let cancelled = tree.iter().any(|step| matches!(step.cancel, TreeCancel::Cancelled(_)));
    if !cancelled {
        if failed > 0 {
            let lines: Vec<String> = tree.iter().filter(|step| step.failed()).map(tree_line).collect();
            return Err(format!("nothing was cancelled; {}", lines.join("; ")));
        }
        return Err(match tree.first().map(|step| &step.cancel) {
            Some(TreeCancel::Settled(status)) => format!("run {run_id} is {status}, and so is everything it fired; there is nothing to cancel"),
            _ => format!("run {run_id}: there is nothing to cancel"),
        });
    }
    let code = i32::from(failed > 0);
    if json {
        let results: Vec<crate::lfjson::TreeResult> = tree
            .iter()
            .map(|step| {
                let (result, error) = match &step.cancel {
                    TreeCancel::Cancelled(cancelled) => (cancel_result(cancelled).to_string(), None),
                    TreeCancel::Settled(status) => (status.clone(), None),
                    TreeCancel::Failed(error) => ("error".to_string(), Some(error.clone())),
                };
                let error = match (error, &step.unlisted) {
                    (Some(error), Some(unlisted)) => Some(format!("{error}; {unlisted}")),
                    (error, unlisted) => error.or_else(|| unlisted.clone()),
                };
                crate::lfjson::TreeResult { run_id: &step.run_id, result, error }
            })
            .collect();
        return crate::lfjson::emit(out, &crate::lfjson::cancel_tree_doc(run_id, &results), code);
    }
    for step in &tree {
        writeln!(out, "{}", tree_line(step)).map_err(|e| e.to_string())?;
    }
    if failed > 0 {
        writeln!(out, "{failed} {} could not be cancelled", if failed == 1 { "run" } else { "runs" }).map_err(|e| e.to_string())?;
    }
    Ok(code)
}

/// One run of the tree's line, and why the runs it fired could not be listed.
fn tree_line(step: &TreeStep) -> String {
    let id = &step.run_id;
    let line = match &step.cancel {
        TreeCancel::Cancelled(cancelled) => cancel_line(id, cancelled),
        TreeCancel::Settled(status) => format!("run {id} is {status}; left as it was"),
        TreeCancel::Failed(error) => format!("run {id} could not be cancelled: {error}"),
    };
    match &step.unlisted {
        Some(unlisted) => format!("{line}; {unlisted}"),
        None => line,
    }
}

/// `listen-fire run --webhook <external> --body <file> [--install <credential>] [--header k:v]…`.
pub struct WebhookFile<'a> {
    pub external: &'a str,
    pub install: Option<&'a str>,
    pub body: &'a PathBuf,
    /// `name:value` each.
    pub headers: &'a [String],
}

pub async fn receive_webhook(session: &Session, file: WebhookFile<'_>) -> Result<Fired, String> {
    let raw_body = std::fs::read(file.body).map_err(|e| format!("{}: {e}", file.body.display()))?;
    let headers = file
        .headers
        .iter()
        .map(|pair| match pair.find(':').filter(|at| *at > 0) {
            Some(at) => Ok((pair[..at].trim().to_lowercase(), pair[at + 1..].trim().to_string())),
            None => Err(format!("--header {pair}: expected name:value")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    crate::doors::receive_webhook(session, Webhook { external: file.external, install: file.install, raw_body: &raw_body, headers: &headers }).await
}
