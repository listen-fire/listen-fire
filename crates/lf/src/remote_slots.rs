//! The models, judge and files slots filled by a module listen-fire does not build
//! in: a network client for each (crate::slot_client), over the slot's
//! methods (docs/contracts/models-slot.md, judge-slot.md, files-slot.md).
//! listen-fire's built-ins stay in process; a project naming another module for one of
//! these slots has it reached here, once per process, before any run.
//!
//! The browser slot is listen-fire's to fill only for the modules it starts: listen-fire
//! itself opens no page, so a browser module's address is handed to them
//! (`LF_BROWSER_URL`, `LF_BROWSER_TOKEN`) for their `ctx.browser`. They call
//! it directly, so listen-fire cannot start it on their first call: a browser module
//! listen-fire starts is started with the session and held from an idle stop.

use std::sync::{Arc, RwLock};

use crate::json::{Js, Obj};
use crate::obj;
use crate::slot_client::SlotClient;

static MODELS: RwLock<Option<Arc<ModelsModule>>> = RwLock::new(None);
static JUDGE: RwLock<Option<Arc<SlotClient>>> = RwLock::new(None);
/// The browser module's address and secret, held for the session.
static BROWSER_HELD: std::sync::Mutex<Option<(crate::module_hosts::Lease, Option<String>)>> = std::sync::Mutex::new(None);

pub fn models() -> Option<Arc<ModelsModule>> {
    MODELS.read().unwrap_or_else(|p| p.into_inner()).clone()
}

pub fn judge() -> Option<Arc<SlotClient>> {
    JUDGE.read().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Reach the project's models, judge, OCR and browser modules that are not
/// built in (the files slot's lives with the run's documents).
pub async fn install(project: &crate::project::Project, credentials: &crate::secrets::Credentials) -> Result<(), String> {
    let core = &project.core;
    let reach = |kind: &str, module: &crate::core::CoreModule| -> Result<Option<Arc<SlotClient>>, String> {
        let process = match &module.fills {
            crate::core::Fills::Process(process) => process,
            crate::core::Fills::BuiltIn => return Ok(None),
            crate::core::Fills::Installed(role) => return Err(crate::module_name::role_not_supported(&role.module, crate::module_name::Doing::Run).to_string()),
        };
        let fields = crate::core::settings_of(credentials, module)?;
        SlotClient::start(kind, &module.name, process, &fields).map(|c| Some(Arc::new(c)))
    };
    install_models(project, credentials)?;
    *JUDGE.write().unwrap_or_else(|p| p.into_inner()) = judge_module(project, credentials)?;
    crate::ocr::install(ocr_module(project, credentials)?);
    let held = match &core.browser {
        Some(module) => match reach("browser", module)? {
            Some(client) => Some(client.hold().await?),
            None => None,
        },
        None => None,
    };
    *BROWSER_HELD.lock().unwrap_or_else(|p| p.into_inner()) = held;
    Ok(())
}

/// The project's models module, kept for the process: what a model call is made through.
pub fn install_models(project: &crate::project::Project, credentials: &crate::secrets::Credentials) -> Result<(), String> {
    *MODELS.write().unwrap_or_else(|p| p.into_inner()) = models_module(project, credentials)?;
    Ok(())
}

/// The project's models module, when one fills the role: run as a process, or installed and kept for
/// the process (crate::kept_module), each counted under the limits it declares.
pub fn models_module(project: &crate::project::Project, credentials: &crate::secrets::Credentials) -> Result<Option<Arc<ModelsModule>>, String> {
    let Some(module) = &project.core.models else { return Ok(None) };
    let client = match &module.fills {
        crate::core::Fills::BuiltIn => return Err(format!("{} is not a models module this listen-fire has", module.written())),
        crate::core::Fills::Process(process) => SlotClient::start("models", &module.name, process, &crate::core::settings_of(credentials, module)?)?,
        // A model call needs no connection of its own: the module's web requests go to the hosts it is lent.
        crate::core::Fills::Installed(role) => crate::core::reach_installed(role, crate::core::Installing { settings: &crate::core::settings_of(credentials, module)?, entry: crate::core::InstallEntry::of(credentials, module), lends: crate::core::Lends::Nothing })?
            .answering_within(crate::role_contract::MODELS.host_waits()),
    };
    let entry = crate::secrets::install_of(credentials, &module.written()).map(|entry| entry.name.clone());
    Ok(Some(Arc::new(ModelsModule::new(Arc::new(client), Counted { module: module.written(), entry }))))
}

/// The project's OCR module, when one fills the role: run as a process, or installed and kept for the
/// process (crate::kept_module). A kept one is sent files up to `LF_ROLE_FILE_MAX_BYTES`; its web requests
/// are not counted toward a run's (crate::run_requests), and its answer is not held to `maxAnswerBytes`.
pub fn ocr_module(project: &crate::project::Project, credentials: &crate::secrets::Credentials) -> Result<Option<crate::ocr::OcrModule>, String> {
    let Some(module) = &project.core.ocr else { return Ok(None) };
    let settings = crate::core::settings_of(credentials, module)?;
    Ok(Some(match &module.fills {
        crate::core::Fills::BuiltIn => return Ok(None),
        crate::core::Fills::Process(process) => crate::ocr::OcrModule::new(Arc::new(SlotClient::start("ocr", &module.name, process, &settings)?)),
        crate::core::Fills::Installed(role) => {
            let client = crate::core::reach_installed(role, crate::core::Installing { settings: &settings, entry: crate::core::InstallEntry::of(credentials, module), lends: crate::core::Lends::Nothing })?
                .answering_within(crate::role_contract::OCR.wait())
                .answering_at_most(crate::role_contract::answer_max_bytes());
            crate::ocr::OcrModule::installed(Arc::new(client), crate::role_contract::file_max_bytes())
        }
    }))
}

/// The project's judge module, when it is not the built in one: run as a process, or installed and kept
/// for the process (crate::kept_module). An installed judge asks the models role through the door
/// this thread serves (crate::llm_calls::open_module_asks), so its asks are answered while this
/// thread awaits it.
pub fn judge_module(project: &crate::project::Project, credentials: &crate::secrets::Credentials) -> Result<Option<Arc<SlotClient>>, String> {
    let module = &project.core.judge;
    let client = match &module.fills {
        crate::core::Fills::BuiltIn => return Ok(None),
        crate::core::Fills::Process(process) => SlotClient::start("judge", &module.name, process, &crate::core::settings_of(credentials, module)?)?,
        crate::core::Fills::Installed(role) => crate::core::reach_installed(role, crate::core::Installing { settings: &crate::core::settings_of(credentials, module)?, entry: crate::core::InstallEntry::of(credentials, module), lends: crate::core::Lends::Nothing })?
            .answering_within(crate::role_contract::JUDGE.host_waits()),
    };
    Ok(Some(Arc::new(client)))
}

/// The files slot's module, when it is not listen-fire's own folder: run as a process, or installed and kept
/// for the process (crate::kept_module). A kept one is lent nothing beyond web requests to the hosts it may
/// reach; it is sent files up to `LF_ROLE_FILE_MAX_BYTES`, its answer is held to `answer_max_bytes`, and its
/// manifest must list every method of the role (crate::files_role::METHODS).
pub fn files(project: &crate::project::Project, credentials: &crate::secrets::Credentials) -> Result<Option<crate::documents::FilesModule>, String> {
    let module = &project.core.files;
    match &module.fills {
        crate::core::Fills::BuiltIn => Ok(None),
        crate::core::Fills::Process(process) => {
            let client = SlotClient::start("files", &module.name, process, &crate::core::settings_of(credentials, module)?)?;
            Ok(Some(crate::documents::FilesModule::Process(client)))
        }
        crate::core::Fills::Installed(role) => Ok(Some(crate::documents::FilesModule::Installed(installed_files(role, crate::core::Installing { settings: &crate::core::settings_of(credentials, module)?, entry: crate::core::InstallEntry::of(credentials, module), lends: crate::core::Lends::Nothing })?))),
    }
}

/// An installed files module as every caller reaches it: `files`, `check` and `connect`.
pub fn installed_files(role: &crate::core::InstalledRole, installing: crate::core::Installing<'_>) -> Result<SlotClient, String> {
    let client = crate::core::reach_installed(role, installing)?
        .answering_within(crate::role_contract::FILES.wait())
        .answering_at_most(crate::role_contract::answer_max_bytes());
    crate::files_role::answers_every_method(&client)?;
    Ok(client)
}

/// The environment a module listen-fire starts reads the browser slot from.
pub fn browser_env() -> Vec<(String, String)> {
    let held = BROWSER_HELD.lock().unwrap_or_else(|p| p.into_inner());
    let Some((lease, bearer)) = held.as_ref() else { return Vec::new() };
    let mut env = vec![("LF_BROWSER_URL".to_string(), lease.address.clone())];
    if let Some(token) = bearer {
        env.push(("LF_BROWSER_TOKEN".to_string(), token.clone()));
    }
    env
}

// ── The models slot ─────────────────────────────────────────────────────────

/// The models slot's module, and the prices it publishes (`models.prices`),
/// asked at its first call and kept for the process.
pub struct ModelsModule {
    pub client: Arc<SlotClient>,
    /// `Some(None)` once asked of a module that publishes none.
    prices: std::sync::Mutex<Option<Option<Arc<crate::models::PriceTable>>>>,
    counted: Counted,
    /// The limits its manifest declares, read at its first call.
    limits: std::sync::OnceLock<Vec<crate::limiter::DeclaredLimit>>,
}

/// What a models module's calls are counted by, as an adapter's are (crate::credential_calls): the
/// module's written form, and the entry its settings are kept under, which is its credential.
pub struct Counted {
    pub module: String,
    pub entry: Option<String>,
}

impl ModelsModule {
    pub fn new(client: Arc<SlotClient>, counted: Counted) -> ModelsModule {
        ModelsModule { client, prices: std::sync::Mutex::new(None), counted, limits: std::sync::OnceLock::new() }
    }

    /// The module's declared limits, from its manifest answer.
    async fn limits(&self) -> Result<&[crate::limiter::DeclaredLimit], String> {
        if let Some(limits) = self.limits.get() {
            return Ok(limits);
        }
        let manifest = self.client.call_async("manifest", Obj::new()).await?;
        let limits = crate::limiter::limits_of(&manifest).map_err(|why| format!("{}'s manifest: {why}", self.client.label))?;
        Ok(self.limits.get_or_init(|| limits))
    }

    /// One `models.call`, counted under the module's declared limits (`counted`).
    pub async fn call(&self, call: &ModelCall<'_>) -> Result<ModelAnswer, String> {
        self.counted(call_model(&self.client, call)).await?
    }

    /// `asking`, holding a place under the module's declared limits for as long as it runs, as an
    /// adapter's call holds one: the permit is released when it ends, or handed to the runtime and
    /// waited for at exit if it is dropped (crate::limiter::release_dropped).
    pub async fn counted<T>(&self, asking: impl std::future::Future<Output = T>) -> Result<T, String> {
        let limits = self.limits().await?;
        let Counted { module, entry } = &self.counted;
        let caller = crate::limiter::Caller { module, install: entry.as_deref(), credential: entry.as_deref(), team: crate::check::LOCAL_TENANT };
        let held = crate::limiter::acquire(&crate::limiter::slot(), &caller.request(limits)).await.map_err(|why| format!("the limiter refused a call to {module}: {why}"))?;
        let answered = asking.await;
        drop(held);
        Ok(answered)
    }

    /// The module's price table; `None` for a module that publishes none. A
    /// failed ask is not kept: the next call asks again.
    pub async fn prices(&self) -> Result<Option<Arc<crate::models::PriceTable>>, String> {
        if let Some(known) = self.prices.lock().unwrap_or_else(|p| p.into_inner()).clone() {
            return Ok(known);
        }
        // Asked only of a module whose manifest lists it: the method is optional.
        let manifest = self.client.call_async("manifest", Obj::new()).await?;
        let lists = |method: &str| manifest.get("methods").and_then(Js::as_array).is_some_and(|methods| methods.iter().any(|m| m.as_str() == Some(method)));
        let published = match lists("models.prices") {
            true => Some(Arc::new(crate::models::price_table_of(&self.client.call_async("models.prices", Obj::new()).await?))),
            false => None,
        };
        *self.prices.lock().unwrap_or_else(|p| p.into_inner()) = Some(published.clone());
        Ok(published)
    }
}

/// One model call as `models.call` asks it (engine-contracts
/// `slots/models.ts` `ModelsCallRequest`).
pub struct ModelCall<'a> {
    pub label: &'a str,
    pub system: &'a str,
    /// The user message as one text, always sent: a module that reads no
    /// blocks is answered as before.
    pub user_message: String,
    /// The same message in pieces, when the prompt has them.
    pub blocks: Option<&'a [crate::llm_calls::UserBlock]>,
    pub model: &'a str,
    pub effort: Option<&'a str>,
    pub max_tokens: u64,
    pub max_continuations: u32,
    /// The run the call is made for, when it is made inside one.
    pub run_id: Option<&'a str>,
}

/// What a models module answered: the text, what it cost, line by line, and
/// the tokens it spent.
pub struct ModelAnswer {
    pub text: String,
    pub cost: Vec<(String, i64)>,
    pub usage: crate::models::TokenCounts,
    /// Still cut off after the module's own continuations.
    pub truncated: bool,
    pub continuations: u32,
    pub effort_stepped_down: Option<(String, String)>,
}

/// One `models.call`.
pub async fn call_model(client: &SlotClient, call: &ModelCall<'_>) -> Result<ModelAnswer, String> {
    let mut params = obj! {
        "label" => Js::str(call.label),
        "system" => Js::str(call.system),
        "userMessage" => Js::str(&call.user_message),
        "model" => Js::str(call.model),
    };
    if let Some(effort) = call.effort {
        params.insert("effort".into(), Js::str(effort));
    }
    params.insert("maxTokens".into(), Js::Num(call.max_tokens.into()));
    params.insert("maxContinuations".into(), Js::Num(call.max_continuations.into()));
    if let Some(blocks) = call.blocks {
        let blocks = blocks
            .iter()
            .map(|block| {
                let mut piece = obj! { "text" => Js::str(&block.text) };
                if block.cache_breakpoint {
                    piece.insert("cacheBreakpoint".into(), Js::Bool(true));
                }
                Js::Obj(piece)
            })
            .collect();
        params.insert("blocks".into(), Js::Arr(blocks));
    }
    if let Some(run_id) = call.run_id {
        params.insert("runId".into(), Js::str(run_id));
    }
    let answer = client.call_async("models.call", params).await?;
    let shape = || format!("{}: models.call answered {}, not {{ text, cost, usage: {{ inputTokens, outputTokens }} }}", client.label, answer.to_json());
    let text = answer.get("text").and_then(Js::as_str).ok_or_else(shape)?;
    // Required, so a run's usage counts a third-party model as the built-in one.
    let usage = answer.get("usage").and_then(usage_of).ok_or_else(shape)?;
    let continuations = match answer.get("continuations") {
        Some(Js::Num(n)) => n.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
        _ => 0,
    };
    let effort_stepped_down = answer.get("effortSteppedDown").and_then(|step| Some((step.get("from")?.as_str()?.to_string(), step.get("to")?.as_str()?.to_string())));
    let cost = checked_cost_lines(answer.get("cost")).map_err(|why| format!("{}: models.call answered {why}", client.label))?;
    Ok(ModelAnswer {
        text: text.to_string(),
        cost,
        usage,
        truncated: answer.get("truncated") == Some(&Js::Bool(true)),
        continuations,
        effort_stepped_down,
    })
}

/// `{ inputTokens, outputTokens, cacheReadTokens?, cacheCreationTokens? }`.
fn usage_of(usage: &Js) -> Option<crate::models::TokenCounts> {
    let count = |key: &str| match usage.get(key) {
        Some(Js::Num(n)) => n.as_u64(),
        _ => None,
    };
    Some(crate::models::TokenCounts {
        input: count("inputTokens")?,
        output: count("outputTokens")?,
        cache_read: count("cacheReadTokens").unwrap_or(0),
        cache_creation: count("cacheCreationTokens").unwrap_or(0),
    })
}

// ── The judge slot ──────────────────────────────────────────────────────────

/// One question for the judge, and the run it is asked for.
pub struct Judging<'a> {
    /// The engine's question as it asked it (its `asserted`, `candidates`, `recordType`,
    /// `constraints`, `languageVersion`).
    pub question: &'a Js,
    /// The run, which the judge's model calls are made for and charged to.
    pub run_id: Option<&'a str>,
    /// What the run may still spend, in microdollars; None: no cap.
    pub budget: Option<f64>,
    /// Where a model call the judge asked that ends after its answer is charged, while the run's segment runs.
    pub late: Option<std::rc::Rc<crate::llm_calls::LateCharges>>,
}

/// The judge's answer to one question: the judge module's when one is
/// installed, else listen-fire's built-in judge (judge=@builtin/none, crate::core)
/// declines and says why, the answer a hosted run gives when its judge call
/// fails. Neither needs a model client of listen-fire's own. An installed judge
/// whose model calls this thread serves is asked in a judgment of its own
/// (crate::llm_calls::judgment): its calls are charged to the run here.
pub async fn judged(judging: Judging<'_>) -> Js {
    let Some(judge) = judge() else {
        return declined("listen-fire's judge (judge=@builtin/none) declines every question yet: an ambiguous match creates a new record".to_owned(), Vec::new());
    };
    #[cfg(feature = "wasm")]
    if judge.kept_module().is_some()
        && let Some(judgments) = crate::llm_calls::module_judgments()
    {
        return judged_by_kept(KeptJudging { judge: &judge, judgments: &judgments, judging }).await;
    }
    arbitrate(&judge, judging.question).await
}

/// An answer that picks nothing, and why, with what was spent finding that out.
fn declined(why: String, cost: Vec<Js>) -> Js {
    Js::from(obj! { "index" => Js::Null, "judgeUnavailable" => Js::str(why), "cost" => Js::Arr(cost) })
}

/// Cost lines as the engine reads them: `{ source, microdollars }`.
fn engine_cost(lines: &[(String, i64)]) -> Vec<Js> {
    lines.iter().map(|(label, micro)| Js::from(obj! { "source" => Js::str(label), "microdollars" => Js::Num((*micro).into()) })).collect()
}

/// A kept judge, the judgments of its door, and the question it is asked.
#[cfg(feature = "wasm")]
pub(crate) struct KeptJudging<'a> {
    pub judge: &'a SlotClient,
    pub judgments: &'a crate::llm_calls::Judgments,
    pub judging: Judging<'a>,
}

/// One `judge.arbitrate` of a kept judge, in a judgment of its own: the asked calls' cost lines, which
/// the host charged as each ended, then the judge's own, checked as a models module's are. A run whose
/// budget refused one of its asks is answered the budget's refusal, as an extraction's refused call is,
/// so it ends as any run over its cap ends.
#[cfg(feature = "wasm")]
pub(crate) async fn judged_by_kept(kept: KeptJudging<'_>) -> Js {
    let KeptJudging { judge: client, judgments, judging } = kept;
    let Judging { question, run_id, budget, late } = judging;
    // A judge run as a process has no copy to retire: it is asked as `judged` asks it.
    let Some(judge) = client.kept_module() else { return arbitrate(client, question).await };
    // The judgment's one deadline is the wait the client holds the judge's call to (the judge role's deadline and its margin).
    let opening = crate::llm_calls::Opening { run_id: run_id.map(str::to_owned), budget, late, within: client.within() };
    let call = client.call_async_coded("judge.arbitrate", arbitrate_params(question));
    let (answered, asked) = crate::llm_calls::judgment(crate::llm_calls::Turn { judgments, judge, opening, judging: call }).await;
    let cost = engine_cost(&asked.lines);
    if asked.over_budget {
        return Js::from(obj! {
            "error" => Js::from(obj! { "kind" => Js::str("budget"), "message" => Js::str(crate::llm_calls::BUDGET_SPENT) }),
            "cost" => Js::Arr(cost),
        });
    }
    match answered {
        Ok(answer) => judge_answer(client, &answer, cost),
        Err(error) => declined(client.text("judge.arbitrate", error), cost),
    }
}

/// What the judge is asked of the engine's question.
fn arbitrate_params(question: &Js) -> Obj {
    let mut params = Obj::new();
    for key in ["asserted", "candidates", "recordType", "constraints", "languageVersion"] {
        if let Some(value) = question.get(key) {
            params.insert(key.into(), value.clone());
        }
    }
    params
}

/// The most one cost line may be: 1,000,000,000,000 microdollars, one million dollars. A line over it is
/// malformed; held under it, no sum of the lines a run could be charged comes near what a cost holds.
pub const COST_LINE_MOST: i64 = 1_000_000_000_000;

/// One cost line's microdollars as a module reported them, checked by the one rule every place a module
/// reports a cost reads them by: a number, not negative, and not over `COST_LINE_MOST`.
pub fn cost_line_microdollars(microdollars: f64) -> Result<f64, &'static str> {
    if !microdollars.is_finite() || microdollars > COST_LINE_MOST as f64 {
        return Err("a malformed cost: a line of more than 1000000000000 microdollars, the most one cost line may be");
    }
    if microdollars < 0.0 {
        return Err("a malformed cost: a line of negative microdollars");
    }
    Ok(microdollars)
}

/// `[{ microdollars, label }]`, every line read or the whole refused: a line with no label, or whose
/// microdollars are not a number, are negative, or are more than one line may be, is malformed. None
/// reported is no cost.
pub fn checked_cost_lines(cost: Option<&Js>) -> Result<Vec<(String, i64)>, String> {
    let Some(cost) = cost else { return Ok(Vec::new()) };
    let lines = cost.as_array().ok_or("a malformed cost: not a list of { microdollars, label } lines")?;
    lines
        .iter()
        .map(|line| {
            let label = line.get("label").and_then(Js::as_str).ok_or("a malformed cost: a line with no label")?;
            let microdollars = match line.get("microdollars") {
                Some(Js::Num(n)) => n.as_f64().ok_or("a malformed cost: a line whose microdollars are not a number")?,
                _ => return Err("a malformed cost: a line whose microdollars are not a number"),
            };
            Ok((label.to_string(), cost_line_microdollars(microdollars)?.round() as i64))
        })
        .collect::<Result<Vec<_>, &str>>()
        .map_err(str::to_owned)
}

/// What cost lines add up to: at most what a cost holds, never past it.
pub fn summed(lines: &[(String, i64)]) -> i64 {
    lines.iter().fold(0, |total, (_, microdollars)| total.saturating_add(*microdollars))
}

/// One `judge.arbitrate`: the engine's question as it asked it (its
/// `asserted`, `candidates`, `recordType`, `constraints`, `languageVersion`),
/// answered `{ index, judgeUnavailable?, cost }`.
pub async fn arbitrate(client: &SlotClient, question: &Js) -> Js {
    arbitrate_warning(Arbitrating { client, question, warn: &|line| eprintln!("{line}") }).await
}

/// One `judge.arbitrate`, and where the line goes when the host stops waiting for it.
pub struct Arbitrating<'a> {
    pub client: &'a SlotClient,
    pub question: &'a Js,
    pub warn: &'a dyn Fn(String),
}

pub async fn arbitrate_warning(arbitrating: Arbitrating<'_>) -> Js {
    let Arbitrating { client, question, warn } = arbitrating;
    match client.call_async_coded("judge.arbitrate", arbitrate_params(question)).await.map_err(|error| {
        if error.host_gave_up() {
            warn(judge_wait_ended(client));
        }
        client.text("judge.arbitrate", error)
    }) {
        Ok(answer) => judge_answer(client, &answer, Vec::new()),
        Err(message) => declined(message, Vec::new()),
    }
}

/// The judge's answer as the engine reads it, after the `asked` cost lines: its index as the judge
/// answered it (the engine reads which candidate it names, or that it names none offered), why it could
/// not judge, and its own cost, checked as a models module's is. A malformed cost declines.
fn judge_answer(client: &SlotClient, answer: &Js, mut asked: Vec<Js>) -> Js {
    match checked_cost_lines(answer.get("cost")) {
        Ok(own) => asked.extend(engine_cost(&own)),
        Err(why) => return declined(format!("{}: judge.arbitrate answered {why}", client.label), asked),
    }
    let mut out = obj! { "index" => answer.get("index").cloned().unwrap_or(Js::Null) };
    if let Some(why) = answer.get("judgeUnavailable").and_then(Js::as_str) {
        out.insert("judgeUnavailable".into(), Js::str(why));
    }
    out.insert("cost".into(), Js::Arr(asked));
    Js::from(out)
}

/// The line left when the host stops waiting for a judge: the judge's instance may still wait on a
/// model call it asked for, whose cost, not known yet, will reach no run. Nothing from the request.
pub(crate) fn judge_wait_ended(client: &SlotClient) -> String {
    let within = client.within().map(|limit| format!(" within {limit:?}")).unwrap_or_default();
    format!("listen-fire: warning: {} did not answer{within}; a model call it asked for may still be running, and its cost will reach no run", client.label)
}

#[cfg(all(test, feature = "wasm"))]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use module_component::Connecting;

    use super::{Counted, ModelsModule};
    use crate::json::Js;
    use crate::kept_module::{KeptModule, Keeping, LENDS_NO_CONNECTIONS};
    use crate::obj;
    use crate::slot_client::SlotClient;

    /// The fixture models module `@acme/echo` (packages/module-kit/__test__/fixtures/models-echo),
    /// declaring one call at a time for each credential (`limited`) or nothing (`unlimited`), kept as
    /// a run keeps an installed models module and counted under `counted_as`, a name of the test's own
    /// so no other test shares its places, and lent the origin of `lent` (a fake's address).
    fn echo(which: &str, counted_as: &str, host_waits: Option<Duration>, lent: &str) -> ModelsModule {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../packages/module-kit/__test__/fixtures/models-echo/echo-{which}.wasm"));
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{} is not built (node packages/module-kit/__test__/fixtures/models-echo/build.mjs {which}): {e}", path.display()));
        let ready = crate::installed::Ready { wasm: path, reaches: Vec::new(), reaches_any_host: None, address_field: None, capabilities: Vec::new(), checked: crate::installed::Checked { bytes, checksum: String::new() } };
        let kept = KeptModule::start(Keeping {
            written: "models=@acme/echo",
            ready,
            contract: &crate::role_contract::MODELS,
            connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
            cache_dir: None,
            base_url_override: Some(lent.to_owned()),
            asking_models: module_component::AskingModels::Refused(crate::kept_module::MODELS_NOT_LENT.to_owned()),
            withholding: None,
        })
        .unwrap();
        let module = crate::module_name::ModuleName::parse("models=@acme/echo").unwrap();
        let client = SlotClient::kept(crate::slot_client::KeptReaching { module: &module, slot: crate::core::Slot::Models, kept, fields: &BTreeMap::new(), entry: crate::core::InstallEntry::Missing, lends: crate::core::Lends::Nothing, hosts: None }).unwrap();
        let client = match host_waits {
            Some(within) => client.answering_within(within),
            None => client,
        };
        ModelsModule::new(Arc::new(client), Counted { module: counted_as.to_owned(), entry: Some("echo-credential".to_owned()) })
    }

    /// A models module's error whose code is one the host gives its own state (E15 finding 1) is taken as
    /// the module's own error: the code the host uses for one, the module's text kept, after its name.
    #[test]
    fn a_models_modules_error_with_a_code_the_host_keeps_for_itself_is_a_plain_module_error() {
        let module = echo("unlimited", "models=@acme/echo#codes", None, "http://127.0.0.1:9");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for code in ["unanswered", "transport", "not_sent", "protocol_refused", "manifest_refused"] {
            let refused = runtime.block_on(module.client.call_async_coded("probe.misbehave", obj! { "how" => Js::str("refuse"), "code" => Js::str(code) })).unwrap_err();
            assert_eq!((refused.code.as_str(), refused.message.as_str()), ("module_error", "the module refused with a code of its own choosing"), "{code}");
            assert_eq!(module.client.text("probe.misbehave", refused), "the models module models=@acme/echo: probe.misbehave: the module refused with a code of its own choosing", "{code}");
        }
    }

    /// When each request reached a fake, and when it was answered.
    type Seen = Arc<Mutex<Vec<(Instant, Instant)>>>;

    /// A fake vendor on loopback answering each GET with "hi" after `delay(n)` for the n-th request.
    fn slow_fake(delay: impl Fn(usize) -> Duration + Send + Sync + 'static) -> (String, Seen) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/slow", listener.local_addr().unwrap());
        let seen: Seen = Arc::default();
        let (delay, kept) = (Arc::new(delay), seen.clone());
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let (delay, seen, asked) = (delay.clone(), kept.clone(), asked.clone());
                std::thread::spawn(move || {
                    let mut received = Vec::new();
                    let mut chunk = [0u8; 4096];
                    while !received.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => received.extend_from_slice(&chunk[..n]),
                        }
                    }
                    let started = Instant::now();
                    std::thread::sleep(delay(asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
                    seen.lock().unwrap().push((started, Instant::now()));
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi");
                });
            }
        });
        (url, seen)
    }

    fn fetching(url: &str) -> crate::json::Obj {
        obj! { "fetch" => Js::str(url) }
    }

    /// Two slow calls asked together, through the one counted path every `models.call` takes.
    fn two_at_once(module: &ModelsModule, url: &str) -> (Result<Js, String>, Result<Js, String>) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let ask = || async { module.counted(module.client.call_async("models.call", fetching(url))).await.and_then(|answered| answered) };
        runtime.block_on(async { tokio::join!(ask(), ask()) })
    }

    #[test]
    fn a_models_module_that_declares_one_call_at_a_time_has_its_second_call_start_after_the_first_ends() {
        let (url, seen) = slow_fake(|_| Duration::from_millis(500));
        let (first, second) = two_at_once(&echo("limited", "models=@acme/echo#one-at-a-time", None, &url), &url);
        assert_eq!((first.unwrap().to_json(), second.unwrap().to_json()), (r#"{"fetched":"hi"}"#.to_owned(), r#"{"fetched":"hi"}"#.to_owned()));
        let seen = seen.lock().unwrap().clone();
        eprintln!("seen: {seen:?}");
        assert_eq!(seen.len(), 2);
        assert!(seen[1].0 >= seen[0].1, "the fake saw the second request only after it answered the first: {seen:?}");
    }

    #[test]
    fn a_models_module_that_declares_no_limit_has_two_calls_overlap() {
        let (url, seen) = slow_fake(|_| Duration::from_millis(500));
        let (first, second) = two_at_once(&echo("unlimited", "models=@acme/echo#no-limit", None, &url), &url);
        assert!(first.is_ok() && second.is_ok(), "{first:?} {second:?}");
        let seen = seen.lock().unwrap().clone();
        eprintln!("seen: {seen:?}");
        assert!(seen[1].0 < seen[0].1, "the fake saw the second request while the first was still waiting: {seen:?}");
    }

    /// A held place would keep the next call waiting for good; each next call is bounded to fail fast instead.
    fn next_call_within(module: &ModelsModule, url: &str, within: Duration) -> Result<Js, String> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let next = module.counted(module.client.call_async("models.call", fetching(url)));
        runtime.block_on(async { tokio::time::timeout(within, next).await }).map_err(|_| "the next call still waited for a place".to_owned()).and_then(|counted| counted).and_then(|answered| answered)
    }

    #[test]
    fn the_place_a_failed_models_call_held_is_released() {
        let (url, _) = slow_fake(|_| Duration::ZERO);
        let module = echo("limited", "models=@acme/echo#failed", None, &url);
        let failed = next_call_within(&module, "http://localhost:9/not-lent", Duration::from_secs(5));
        assert!(failed.as_ref().is_err_and(|why| !why.contains("still waited")), "the call failed in the module: {failed:?}");
        assert_eq!(next_call_within(&module, &url, Duration::from_secs(5)).unwrap().to_json(), r#"{"fetched":"hi"}"#);
    }

    #[test]
    fn the_place_a_models_call_held_is_released_when_the_hosts_wait_for_it_ends() {
        let (url, seen) = slow_fake(|nth| if nth == 0 { Duration::from_secs(4) } else { Duration::ZERO });
        let module = echo("limited", "models=@acme/echo#host-wait", Some(Duration::from_millis(300)), &url);
        let ended = next_call_within(&module, &url, Duration::from_secs(5)).unwrap_err();
        assert_eq!(ended, "the models module models=@acme/echo: models.call: did not answer within 300ms");
        let started = Instant::now();
        assert_eq!(next_call_within(&module, &url, Duration::from_secs(3)).unwrap().to_json(), r#"{"fetched":"hi"}"#);
        assert!(started.elapsed() < Duration::from_secs(2), "the next call did not wait for the first request to end: {:?}", started.elapsed());
        assert_eq!(seen.lock().unwrap().len(), 1, "only the second request has been answered yet; the first still runs in the loaded copy");
    }
}
