//! The engine's model requests, answered by the module that fills the models role
//! (crate::remote_slots): `llm.extractCall.call` (the extraction call's, its prompt as blocks
//! with cache breakpoints); the judge's `llm.arbitrateEntities` needs no model client
//! (crate::remote_slots::judged). As movement-engine's `metered.ts` makes them: each call runs
//! under its request's budget, is charged what the module answers it cost, and a call refused
//! past its budget answers the refusal as data.

use std::cell::{Cell, RefCell};

use serde_json::Value as Json;

use crate::json::{Js, Obj};
use crate::models;
use crate::obj;
use crate::remote_slots::ModelsModule;

/// How many times a cut off reply is continued with the guard off (`MAX_CHAT_CONTINUATIONS`).
pub const MAX_CHAT_CONTINUATIONS: u32 = 5;

/// A user turn block: the end of one marked `cache_breakpoint` is a cache breakpoint.
pub struct UserBlock {
    pub text: String,
    pub cache_breakpoint: bool,
}

pub enum UserMessage {
    Text(String),
    Blocks(Vec<UserBlock>),
}

/// Why a model call failed.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatError {
    /// The call's budget was spent before a request: nothing was sent.
    BudgetSpent,
    /// The module or its vendor failed; the message is the run's failure.
    Failed(String),
}

/// What a model call meets when nothing fills the models role: `check` and the start of a run refuse
/// a program that asks a model then (crate::models_role), so this is a call nothing announced, such
/// as a plugin's through the models door.
pub const MODELS_ROLE_EMPTY: &str = "nothing fills the models role, so no model can be asked: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: { models: \"@lf/anthropic\" } (MODELS_ROLE_EMPTY)";

// ── The output ceiling ──────────────────────────────────────────────────────
//
// A loop guard for a model that loops, off unless the deployment sets
// `EXTRACTION_OUTPUT_BUDGET=1` (or `true`), as the hosted product reads it.
// Off, a call that names no ceiling gets the flat one and the chat's own five
// continuations. On, the ceiling is sized from what the call was asked about
// and one continuation is allowed: an extraction restates its own input, so a
// reply that has spent four times its input and wants more is far likelier to
// be looping than mid-answer.

/// The flat ceiling with the guard off, and the hard ceiling with it on.
const EXTRACTION_MAX_TOKENS: u64 = 32_000;
/// The floor with the guard on: a tiny input can still ask for a real answer.
const EXTRACTION_MIN_TOKENS: u64 = 8_000;
/// Output tokens allowed per token of input, with the guard on.
const EXTRACTION_OUTPUT_RATIO: f64 = 4.0;
/// Rough characters per token; only sizes a budget, so being off costs nothing.
const CHARS_PER_TOKEN: f64 = 4.0;
/// Continuations after a cut-off reply, with the guard on.
const EXTRACTION_MAX_CONTINUATIONS: u32 = 1;

const OUTPUT_BUDGET_ENV_VAR: &str = "EXTRACTION_OUTPUT_BUDGET";

/// Whether the deployment switched the guard on; anything but `1` or `true`
/// leaves it off, in every environment.
fn output_budget_on() -> bool {
    matches!(std::env::var(OUTPUT_BUDGET_ENV_VAR).as_deref(), Ok("1" | "true"))
}

/// `extractionMaxTokens`: the ceiling sized from the call's input. Lengths
/// are counted in UTF-16 units, as the TypeScript host counts them.
fn extraction_max_tokens(system: &str, user: &UserMessage) -> u64 {
    let user_units = match user {
        UserMessage::Text(text) => text.encode_utf16().count(),
        // The blocks as one text, joined as the TypeScript client joins them.
        UserMessage::Blocks(blocks) => {
            blocks.iter().map(|b| b.text.encode_utf16().count()).sum::<usize>() + 2 * blocks.len().saturating_sub(1)
        }
    };
    let input_tokens = (system.encode_utf16().count() + user_units) as f64 / CHARS_PER_TOKEN;
    let proportional = (input_tokens * EXTRACTION_OUTPUT_RATIO).ceil() as u64;
    proportional.clamp(EXTRACTION_MIN_TOKENS, EXTRACTION_MAX_TOKENS)
}

pub(crate) const BUDGET_SPENT: &str = "this run's cost budget is spent: the priced call was refused before it started";

/// Why a request was not answered.
pub enum Failed {
    /// The request itself is malformed: a fault in the caller, not the run's.
    Fault(String),
    /// The call failed; the run fails with this message. `cost` is the cost lines of what the vendor
    /// billed before the call failed: the host answers them with the error, and the engine charges them.
    Run { message: String, cost: Js },
}

/// Serve one `llm` request of the engine.
/// `run_id`: the run the request is made inside, which a models module is told.
pub async fn serve(label: &str, args: &Json, run_id: Option<&str>) -> Result<Js, Failed> {
    serve_by(crate::remote_slots::models().as_deref(), label, args, run_id).await
}

async fn serve_by(models: Option<&ModelsModule>, label: &str, args: &Json, run_id: Option<&str>) -> Result<Js, Failed> {
    match label {
        "llm.extractCall.call" => {
            let mut request = ModelRequest::read(label, args).map_err(Failed::Fault)?;
            request.output_budget = output_budget_on();
            request.run_id = run_id.map(str::to_string);
            let meter = Meter::new(request.budget);
            let answered = answer(models, &request, &meter).await;
            match answered {
                Ok(mut answer) => {
                    answer.insert("cost".into(), meter.lines());
                    Ok(Js::Obj(answer))
                }
                Err(ChatError::BudgetSpent) => Ok(refused(&meter)),
                Err(ChatError::Failed(message)) => Err(Failed::Run { message, cost: meter.lines() }),
            }
        }
        other => Err(Failed::Fault(format!("the host has no route for {other}"))),
    }
}

/// A budget refusal, with what the call spent first (`refusingPastBudget`).
fn refused(meter: &Meter) -> Js {
    Js::Obj(obj! {
        "error" => Js::Obj(obj! { "kind" => Js::str("budget"), "message" => Js::str(BUDGET_SPENT) }),
        "cost" => meter.lines(),
    })
}

// ── One priced call's meter ─────────────────────────────────────────────────

/// What one priced call has spent, refusing priced work past its budget
/// (`SpendMeter`).
struct Meter {
    remaining: Option<f64>,
    spent: Cell<i64>,
    by_source: RefCell<Vec<(String, i64)>>,
}

impl Meter {
    fn new(remaining: Option<f64>) -> Meter {
        Meter { remaining, spent: Cell::new(0), by_source: RefCell::new(Vec::new()) }
    }

    fn open(&self) -> bool {
        self.remaining.is_none_or(|remaining| (self.spent.get() as f64) < remaining)
    }

    /// Whether a call that cannot cost less than `floor` microdollars fits
    /// what is left: one that cannot is refused before it is made, not after
    /// it has spent past the cap.
    fn affords(&self, floor: f64) -> bool {
        self.open() && self.remaining.is_none_or(|remaining| self.spent.get() as f64 + floor <= remaining)
    }

    fn charge(&self, source: String, microdollars: i64) {
        self.spent.set(self.spent.get().saturating_add(microdollars));
        let mut by_source = self.by_source.borrow_mut();
        match by_source.iter_mut().find(|(name, _)| *name == source) {
            Some((_, total)) => *total = total.saturating_add(microdollars),
            None => by_source.push((source, microdollars)),
        }
    }

    /// What was charged, line by line.
    fn charged(&self) -> Vec<(String, i64)> {
        self.by_source.borrow().clone()
    }

    fn lines(&self) -> Js {
        Js::Arr(
            self.by_source
                .borrow()
                .iter()
                .map(|(source, microdollars)| Js::Obj(obj! { "source" => Js::str(source), "microdollars" => Js::Num((*microdollars).into()) }))
                .collect(),
        )
    }
}

// ── The models door ─────────────────────────────────────────────────────────

/// One call through the host's models door (protocol.ts `HostModelRequest`),
/// made by `models`, the models role's module, for a module that asked: the reply's
/// text (and, for a `schema` request, the reply read as JSON in `data`), and
/// its cost as `{ microdollars, label }` lines. An ask that carries `budget` (what the run may still
/// spend: the call's, less what its earlier asks cost) is held to it as a judge's ask is held to its
/// judgment's: one that would take the run past it is answered `{ error: { kind: "budget", message }, cost }`
/// before the models module is asked. An ask with none (made outside a step of a run, or by a kit built
/// before the budget) is answered and charged to no run here: a served module's call is charged to its run
/// through that module's own answer.
/// The module's failure is passed on as it words it: an installed models module
/// strips its key and its address from its own texts.
pub async fn host_model_call(body: &Js, models: Option<&ModelsModule>) -> Result<Js, String> {
    let meter = Meter::new(asked_budget(body)?);
    match asked_call(body, models, &meter).await {
        Ok(answer) => Ok(answer),
        Err(ChatError::BudgetSpent) => Ok(Js::Obj(obj! {
            "error" => Js::Obj(obj! { "kind" => Js::str("budget"), "message" => Js::str(BUDGET_SPENT) }),
            "cost" => door_cost(&meter.charged()),
        })),
        Err(ChatError::Failed(message)) => Err(message),
    }
}

/// What the run may still spend, as an ask carries it (`budget.remainingMicrodollars`); none when it
/// carries none or the run has no cap.
fn asked_budget(body: &Js) -> Result<Option<f64>, String> {
    const SHAPE: &str = "a budget is {remainingMicrodollars: number | null}";
    match body.get("budget") {
        None | Some(Js::Null) => Ok(None),
        Some(budget @ Js::Obj(_)) => match budget.get("remainingMicrodollars") {
            Some(Js::Num(n)) => n.as_f64().map(Some).ok_or_else(|| SHAPE.to_owned()),
            None | Some(Js::Null) => Ok(None),
            Some(_) => Err(SHAPE.to_owned()),
        },
        Some(_) => Err(SHAPE.to_owned()),
    }
}

/// `host_model_call` under `meter`: checked against what it has left before the call, by the check an
/// extraction's call gets (`answer`), and charged what the call cost, whether it then failed or not.
async fn asked_call(body: &Js, models: Option<&ModelsModule>, meter: &Meter) -> Result<Js, ChatError> {
    let text = |name: &str| body.get(name).and_then(Js::as_str).map(str::to_string);
    let (Some(label), Some(system), Some(user)) = (text("label"), text("system"), text("userMessage")) else {
        return Err(ChatError::Failed("a models door request is { label, system, userMessage, model?, effort?, maxTokens?, schema?, runId? }".into()));
    };
    let model = text("model").unwrap_or_else(|| "sonnet".into());
    let wire_model = models::wire_model(&model).ok_or_else(|| ChatError::Failed(format!("model {model} is not a model a call names")))?;
    // A schema is asked for in words and the reply read as JSON (the
    // TypeScript host forces a tool call instead).
    let system = match body.get("schema") {
        Some(schema) => format!("{system}\n\nAnswer with one JSON value matching this JSON schema, and nothing else:\n{}", schema.to_json()),
        None => system,
    };
    let positive = || ChatError::Failed("maxTokens: expected a positive whole number".into());
    // The models slot's output ceiling (`models.call`'s `maxTokens`).
    let max_tokens = match body.get("maxTokens") {
        None | Some(Js::Null) => None,
        Some(Js::Num(n)) => Some(n.as_u64().filter(|n| *n > 0).ok_or_else(positive)?),
        Some(_) => return Err(positive()),
    };
    let request = ModelRequest {
        label,
        system,
        user: UserMessage::Text(user),
        wire_model,
        effort: text("effort"),
        max_tokens,
        budget: None,
        reports_usage: true,
        output_budget: false,
        run_id: text("runId"),
    };
    let mut reply = answer(models, &request, meter).await?;
    let mut out = Obj::new();
    out.insert("text".into(), reply.swap_remove("rawText").unwrap_or(Js::str("")));
    if body.get("schema").is_some() {
        out.insert("data".into(), reply.swap_remove("parsedJson").unwrap_or(Js::Null));
    }
    out.insert("cost".into(), door_cost(&meter.charged()));
    if let Some(usage) = reply.swap_remove("usage") {
        out.insert("usage".into(), usage);
    }
    Ok(Js::Obj(out))
}

/// Cost lines as the models door answers them: `{ microdollars, label }`.
fn door_cost(lines: &[(String, i64)]) -> Js {
    Js::Arr(lines.iter().map(|(source, microdollars)| Js::Obj(obj! { "microdollars" => Js::Num((*microdollars).into()), "label" => Js::str(source) })).collect())
}

/// What a run is charged for the model calls a judgment asked that ended after the judgment was
/// answered: kept while the run's segment runs, and added to the run when it ends (`close`). A call
/// that ends after that leaves the line `unanswered`.
#[derive(Default)]
pub struct LateCharges {
    closed: Cell<bool>,
    microdollars: Cell<i64>,
}

impl LateCharges {
    /// No call is charged here from now on: what was is the answer.
    pub fn close(&self) -> i64 {
        self.closed.set(true);
        self.microdollars.get()
    }

    /// What was charged so far, the charges left open.
    #[cfg(test)]
    pub fn so_far(&self) -> i64 {
        self.microdollars.get()
    }

    /// Whether the lines were charged: false once closed.
    #[cfg(feature = "wasm")]
    fn charge(&self, lines: &[(String, i64)]) -> bool {
        if self.closed.get() {
            return false;
        }
        self.microdollars.set(self.microdollars.get().saturating_add(crate::remote_slots::summed(lines)));
        true
    }
}

/// The most model calls installed modules may have in flight through one door at once, whichever
/// instances asked them: a judge's instance is held to `MODEL_CALLS_PER_INSTANCE`, and an instance that
/// ends leaves its calls running while the next one asks more. An ask over the bound waits for a place;
/// the asker's own deadline bounds that wait.
#[cfg(feature = "wasm")]
pub const ASKED_CALLS_IN_FLIGHT: usize = 8;

/// Why an ask that belongs to no judgment in flight is not made.
#[cfg(feature = "wasm")]
pub const ASKED_BETWEEN_JUDGMENTS: &str = "listen-fire makes a judge's model calls only while it waits for that judge's answer; this one was asked after";

/// A door served on this thread, and the judgments its asks belong to. A module kept to fill the judge
/// role is lent another door to the same channel (`ModelsDoor::another`), its own.
#[cfg(feature = "wasm")]
#[derive(Clone)]
pub struct ServedDoor {
    pub door: module_component::ModelsDoor,
    pub judgments: std::rc::Rc<Judgments>,
}

#[cfg(feature = "wasm")]
thread_local! {
    /// The door this thread serves, for the modules it reaches (crate::kept_module::reach).
    static MODULE_ASKS: RefCell<Option<ServedDoor>> = const { RefCell::new(None) };
}

/// Serves model asks on this thread's task set from now on, for the installed modules this thread
/// reaches: the thread that opens it awaits the judge it lends it to (`SlotClient::call_async`), so
/// it is free to serve the judge's asks while it waits.
#[cfg(feature = "wasm")]
pub fn open_module_asks() {
    let served = serve_module_asks(Serving::on_the_error_output(ASKED_CALLS_IN_FLIGHT));
    MODULE_ASKS.with(|asks| *asks.borrow_mut() = Some(served));
}

/// Serves `served`'s asks on this thread from now on, as `open_module_asks` serves the process's.
#[cfg(all(test, feature = "wasm"))]
pub fn serve_these_asks(served: ServedDoor) {
    MODULE_ASKS.with(|asks| *asks.borrow_mut() = Some(served));
}

/// The door this thread serves, if it opened one.
#[cfg(feature = "wasm")]
pub fn module_asks() -> Option<module_component::ModelsDoor> {
    MODULE_ASKS.with(|asks| asks.borrow().as_ref().map(|served| served.door.clone()))
}

/// The judgments of the door this thread serves, if it opened one.
#[cfg(feature = "wasm")]
pub fn module_judgments() -> Option<std::rc::Rc<Judgments>> {
    MODULE_ASKS.with(|asks| asks.borrow().as_ref().map(|served| served.judgments.clone()))
}

#[cfg(feature = "wasm")]
thread_local! {
    static ADAPTER_ASKS: RefCell<Option<module_component::ModelsDoor>> = const { RefCell::new(None) };
}

/// The door an adapter or a plugin component that declares `models` is lent, one per thread and opened on first use.
/// Its asks belong to no judgment: each is made as `host_model_call` makes it, and the answer carries its `cost`,
/// which the module's kit adds to its own answer. As for a process module, that cost is charged to a run only while a
/// step of the run is calling the module (`protocol::spending`); an ask made at any other time is answered and charged to no run.
/// An ask is held to the budget it carries, which the call carried to the module (`host_model_call`).
#[cfg(feature = "wasm")]
pub fn adapter_door() -> module_component::ModelsDoor {
    ADAPTER_ASKS.with(|opened| {
        opened
            .borrow_mut()
            .get_or_insert_with(|| {
                let (door, mut asks) = module_component::ModelsDoor::open();
                tokio::task::spawn_local(async move {
                    while let Some(module_component::ModelAsk { request, answer, .. }) = asks.recv().await {
                        tokio::task::spawn_local(async move {
                            let body = Js::parse(request.as_bytes()).map_err(|_| "the model request is not JSON".to_owned());
                            let answered = match body {
                                Ok(body) => host_model_call(&body, crate::remote_slots::models().as_deref()).await.map(|answer| answer.to_json()),
                                Err(refused) => Err(refused),
                            };
                            let _ = answer.send(answered);
                        });
                    }
                });
                door
            })
            .clone()
    })
}

/// How a door serves its asks: at most `in_flight` calls at once, where a warning goes, and what
/// answers them.
#[cfg(feature = "wasm")]
pub struct Serving {
    pub in_flight: usize,
    pub warn: std::rc::Rc<dyn Fn(String)>,
    /// The models role's module when a call is made: read at each call, since the door is opened
    /// before the role's module is reached (crate::runs::open_session).
    pub models: std::rc::Rc<dyn Fn() -> Option<std::sync::Arc<ModelsModule>>>,
}

#[cfg(feature = "wasm")]
impl Serving {
    /// The process's models role, the warnings on the error output.
    pub fn on_the_error_output(in_flight: usize) -> Serving {
        Serving { in_flight, warn: std::rc::Rc::new(|line| eprintln!("{line}")), models: std::rc::Rc::new(crate::remote_slots::models) }
    }
}

/// The judgments the asks served on this thread belong to. A kept judge is sent one judgment at a time
/// (`turn`, held by the thread that awaits the judge and serves its asks), so every ask the judge's copy
/// sends through its door while a judgment is in flight is that judgment's, and the run's it is made for:
/// the host knows the run by the door, without the module saying so.
#[cfg(feature = "wasm")]
pub struct Judgments {
    turn: tokio::sync::Mutex<()>,
    /// The last judgment opened.
    current: RefCell<Option<std::rc::Rc<Judgment>>>,
}

/// What a judgment is made for.
#[cfg(feature = "wasm")]
#[derive(Default)]
pub struct Opening {
    /// The run, which the models module is told in place of whatever the asking module wrote.
    pub run_id: Option<String>,
    /// What the run may still spend, in microdollars (the engine's `remainingMicrodollars`); None: no cap.
    pub budget: Option<f64>,
    /// Where a call that ends after the judgment was answered is charged; None: nowhere, so it leaves
    /// the line `unanswered`.
    pub late: Option<std::rc::Rc<LateCharges>>,
    /// The one deadline of the whole judgment, from when it takes its turn: the judge's call, and the wait
    /// for the calls it asked. None: the judge role's wait for a call (`role_contract::JUDGE.host_waits()`).
    pub within: Option<std::time::Duration>,
}

#[cfg(feature = "wasm")]
struct Judgment {
    opening: Opening,
    /// The judge, as messages name it.
    judge: String,
    /// The door of the copy it was sent to: only asks through it are its own. None: the copy is lent none.
    door: Option<module_component::ModelsDoor>,
    /// Its asks are the ones numbered after this: the door's count when it opened.
    after: u64,
    /// The door's count once the judge answered: an ask numbered past it is not this judgment's.
    until: Cell<Option<u64>>,
    received: Cell<u64>,
    in_flight: Cell<usize>,
    changed: tokio::sync::Notify,
    /// What its asked calls cost, until it was answered.
    spent: Meter,
    answered: Cell<bool>,
    /// The host no longer waits for the judgment: an ask not yet made is not made.
    left: Cell<bool>,
    /// An ask was refused because the run's budget is spent.
    over_budget: Cell<bool>,
}

#[cfg(feature = "wasm")]
impl Judgment {
    fn owns(&self, door: u64, number: u64) -> bool {
        self.door.as_ref().is_some_and(|own| own.id() == door) && number > self.after && self.until.get().is_none_or(|until| number <= until)
    }

    /// How many asks the copy's door has handed on.
    fn sent(&self) -> u64 {
        self.door.as_ref().map_or(0, module_component::ModelsDoor::sent)
    }

    /// What the run may still spend on the next asked call: its budget less what this judgment spent.
    fn remaining(&self) -> Option<f64> {
        self.opening.budget.map(|budget| budget - self.spent.spent.get() as f64)
    }

    /// Charges one ended call's cost lines, exactly once: to the judgment while it is not answered, else
    /// to its run while the run's segment runs. False when they reached no run.
    fn charge(&self, lines: &[(String, i64)]) -> bool {
        if !self.answered.get() {
            for (source, microdollars) in lines {
                self.spent.charge(source.clone(), *microdollars);
            }
            return true;
        }
        self.opening.late.as_ref().is_some_and(|late| late.charge(lines))
    }

    fn ended(&self) {
        self.in_flight.set(self.in_flight.get() - 1);
        self.changed.notify_one();
    }
}

/// Answered as the judgment leaves: from then on its asks are not made, and its calls still running are
/// charged as late. Unless the judge answered, an error of its own included (`keeps_copy`), the judge's copy is retired, so
/// nothing it asks later is made for another judgment. Set on the way out of `judgment`, whether it was
/// answered or its caller stopped waiting (a cancelled run drops it).
#[cfg(feature = "wasm")]
struct Leaving<'a> {
    judgment: &'a Judgment,
    judge: &'a crate::kept_module::KeptModule,
    keeps_copy: bool,
}

#[cfg(feature = "wasm")]
impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        self.judgment.left.set(true);
        self.judgment.answered.set(true);
        if !self.keeps_copy {
            self.judge.retire();
        }
    }
}

/// What a judgment's asked calls came to: their cost lines, merged by label, and whether one was refused
/// because the run's budget is spent.
#[cfg(feature = "wasm")]
pub struct Asked {
    pub lines: Vec<(String, i64)>,
    pub over_budget: bool,
}

/// What one judgment is made of: the thread's judgments, the judge's kept module, what it is made for,
/// and the call to the judge.
#[cfg(feature = "wasm")]
pub struct Turn<'a, F> {
    pub judgments: &'a Judgments,
    pub judge: &'a crate::kept_module::KeptModule,
    pub opening: Opening,
    pub judging: F,
}

/// One judgment: `judging`, the call to the judge, made in its turn, with every ask the judge sends
/// meanwhile made for the run `opening` names. It is not answered until the asks the judge sent before
/// it answered have ended, whatever the judge answered, an error of any code included. The whole of it,
/// the judge's call and that wait, has one deadline (`within`), taken when the judgment has its turn.
/// When it passes, or the host's own wait for the judge's call ends first (crate::slot_client::Decided,
/// never a code the judge wrote), the host gave up: the judgment ends as an unanswered one, asks not yet
/// made are not made, those running are charged as late, the judge's copy is retired
/// (crate::kept_module::KeptModule::retire), and the turn goes to the next judgment, which a fresh
/// instance answers.
#[cfg(feature = "wasm")]
pub async fn judgment<F>(turn: Turn<'_, F>) -> (Result<Js, crate::slot_client::SlotError>, Asked)
where
    F: std::future::Future<Output = Result<Js, crate::slot_client::SlotError>>,
{
    let Turn { judgments, judge, opening, judging } = turn;
    let _turn = judgments.turn.lock().await;
    let within = opening.within.unwrap_or(crate::role_contract::JUDGE.host_waits());
    let deadline = tokio::time::Instant::now() + within;
    let door = judge.door();
    let judgment = std::rc::Rc::new(Judgment {
        opening,
        judge: judge.label.clone(),
        after: door.as_ref().map_or(0, module_component::ModelsDoor::sent),
        door,
        until: Cell::new(None),
        received: Cell::new(0),
        in_flight: Cell::new(0),
        changed: tokio::sync::Notify::new(),
        spent: Meter::new(None),
        answered: Cell::new(false),
        left: Cell::new(false),
        over_budget: Cell::new(false),
    });
    *judgments.current.borrow_mut() = Some(judgment.clone());
    let mut leaving = Leaving { judgment: &judgment, judge, keeps_copy: false };
    let host_gave_up = |answered: &Result<Js, crate::slot_client::SlotError>| answered.as_ref().is_err_and(crate::slot_client::SlotError::host_gave_up);
    let whole = async {
        let answered = judging.await;
        if !host_gave_up(&answered) {
            // The asks it sent before it answered: received here, made, and ended before the answer is taken.
            let until = judgment.sent();
            judgment.until.set(Some(until));
            while judgment.received.get() < until - judgment.after || judgment.in_flight.get() > 0 {
                judgment.changed.notified().await;
            }
        }
        answered
    };
    let answered = tokio::time::timeout_at(deadline, whole).await.unwrap_or_else(|_| Err(crate::slot_client::unanswered(within)));
    leaving.keeps_copy = !host_gave_up(&answered);
    drop(leaving);
    (answered, Asked { lines: judgment.spent.charged(), over_budget: judgment.over_budget.get() })
}

/// Serves, on this thread's task set, the model calls a module asks through `lf:module/host-models`
/// (module_component's `ModelsDoor`): each is `asked_call`, the call a served module's door makes, made
/// here and never on the asking module's thread, at most `in_flight` at once. Each ask belongs to the
/// judgment in flight when it was sent through the door of the copy that judgment was sent to
/// (`Judgments`), or is not made: the run it is made for is that
/// judgment's, its budget is checked before the call, and its cost is charged to the judgment. An ask
/// whose judgment the host stopped waiting for, or whose module stopped waiting, while it waited for a
/// place is not made. A call already made runs to its end, so it holds its place under the models
/// role's limits until the vendor or the host's wait ends it; if its judgment was answered by then and
/// its run cannot be charged, the line `unanswered` says what it cost.
#[cfg(feature = "wasm")]
pub fn serve_module_asks(serving: Serving) -> ServedDoor {
    use std::rc::Rc;
    let (door, mut asks) = module_component::ModelsDoor::open();
    let judgments = Rc::new(Judgments { turn: tokio::sync::Mutex::new(()), current: RefCell::new(None) });
    let places = std::sync::Arc::new(tokio::sync::Semaphore::new(serving.in_flight));
    let Serving { warn, models, .. } = serving;
    let serving_judgments = judgments.clone();
    tokio::task::spawn_local(async move {
        while let Some(module_component::ModelAsk { request, answer, door, number }) = asks.recv().await {
            let Some(judgment) = serving_judgments.current.borrow().clone().filter(|judgment| judgment.owns(door, number)) else {
                let _ = answer.send(Err(ASKED_BETWEEN_JUDGMENTS.to_owned()));
                continue;
            };
            judgment.received.set(judgment.received.get() + 1);
            judgment.in_flight.set(judgment.in_flight.get() + 1);
            judgment.changed.notify_one();
            let (models, places, warn) = (models.clone(), places.clone(), warn.clone());
            tokio::task::spawn_local(async move {
                make_asked(Making { judgment: &judgment, request, answer, places, models: &*models, warn: &*warn }).await;
                judgment.ended();
            });
        }
    });
    ServedDoor { door, judgments }
}

/// One ask a judgment owns, and what it is made with.
#[cfg(feature = "wasm")]
struct Making<'a> {
    judgment: &'a Judgment,
    request: String,
    answer: tokio::sync::oneshot::Sender<Result<String, String>>,
    places: std::sync::Arc<tokio::sync::Semaphore>,
    models: &'a dyn Fn() -> Option<std::sync::Arc<ModelsModule>>,
    warn: &'a dyn Fn(String),
}

#[cfg(feature = "wasm")]
async fn make_asked(making: Making<'_>) {
    let Making { judgment, request, answer, places, models, warn } = making;
    // Held until the call ends, whoever still waits for it.
    let Ok(_place) = places.acquire_owned().await else { return };
    if judgment.left.get() {
        let _ = answer.send(Err(ASKED_BETWEEN_JUDGMENTS.to_owned()));
        return;
    }
    // Nobody would read the answer, so the paid call is not made, and the place goes back.
    if answer.is_closed() {
        return;
    }
    let mut body = Js::parse(request.as_bytes());
    // The run is the judgment's: whatever the module wrote there is not sent.
    if let Ok(Js::Obj(fields)) = &mut body {
        match &judgment.opening.run_id {
            Some(run_id) => {
                fields.insert("runId".into(), Js::str(run_id));
            }
            None => {
                fields.swap_remove("runId");
            }
        }
    }
    let meter = Meter::new(judgment.remaining());
    let _running = StillRunning::listed(&judgment.judge, judgment.opening.run_id.as_deref());
    let answered = match &body {
        Ok(body) => asked_call(body, models().as_deref(), &meter).await,
        // The parser's message may quote the request.
        Err(_) => Err(ChatError::Failed("the model request is not JSON".to_owned())),
    };
    if matches!(answered, Err(ChatError::BudgetSpent)) {
        judgment.over_budget.set(true);
    }
    let cost = meter.charged();
    let failed = answered.is_err();
    let reached_a_run = judgment.charge(&cost);
    let _ = answer.send(answered.map(door_answer).map_err(|refused| match refused {
        ChatError::BudgetSpent => BUDGET_SPENT.to_owned(),
        ChatError::Failed(message) => message,
    }));
    if !reached_a_run {
        let model = body.as_ref().ok().and_then(|body| body.get("model")).and_then(Js::as_str).unwrap_or("sonnet").to_owned();
        warn(unanswered(&Unanswered { model: &model, cost: &cost, failed }));
    }
}

/// What the door hands the judge back: the answer without its cost. The host has charged that cost to the
/// run itself; a judge handed it could report it again on its own answer, and it would be charged twice.
#[cfg(feature = "wasm")]
fn door_answer(answer: Js) -> String {
    let answer = match answer {
        Js::Obj(mut answer) => {
            answer.shift_remove("cost");
            Js::Obj(answer)
        }
        other => other,
    };
    answer.to_json()
}

/// A model call a judge asked for, made and not yet ended: the judge whose judgment asked it, and the run.
#[cfg(feature = "wasm")]
struct Running {
    number: u64,
    judge: String,
    run_id: Option<String>,
}

/// The asked calls running in this process, whichever thread serves their door.
#[cfg(feature = "wasm")]
static RUNNING: std::sync::Mutex<Vec<Running>> = std::sync::Mutex::new(Vec::new());

#[cfg(feature = "wasm")]
static RUNNING_NUMBERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// An asked call listed as running for as long as this is held.
#[cfg(feature = "wasm")]
struct StillRunning(u64);

#[cfg(feature = "wasm")]
impl StillRunning {
    fn listed(judge: &str, run_id: Option<&str>) -> StillRunning {
        let number = RUNNING_NUMBERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let running = Running { number, judge: judge.to_owned(), run_id: run_id.map(str::to_owned) };
        RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(running);
        StillRunning(number)
    }
}

#[cfg(feature = "wasm")]
impl Drop for StillRunning {
    fn drop(&mut self) {
        RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|running| running.number != self.0);
    }
}

/// One warning line for each model call a judge asked for that still runs as listen-fire exits: the host
/// gave up on its judgment (its deadline passed, or its run was cancelled), and listen-fire does not wait
/// for the call at exit, so its cost reaches no run.
#[cfg(feature = "wasm")]
pub fn still_running_at_exit() -> Vec<String> {
    let running = RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    running
        .iter()
        .map(|call| {
            let run = call.run_id.as_deref().map_or_else(|| "no run".to_owned(), |run| format!("the run {run}"));
            format!("listen-fire: warning: a model call {} asked for {run} was still running when listen-fire exited; its cost is on no run because listen-fire exited before it ended", call.judge)
        })
        .collect()
}

/// `still_running_at_exit`, written to stderr.
#[cfg(feature = "wasm")]
pub fn warn_of_calls_still_running() {
    for line in still_running_at_exit() {
        eprintln!("{line}");
    }
}

/// A model call an installed module asked for, ended after the judgment that asked it was answered,
/// when its run could no longer be charged.
pub struct Unanswered<'a> {
    /// The model the request named.
    pub model: &'a str,
    pub cost: &'a [(String, i64)],
    /// The call failed.
    pub failed: bool,
}

/// The one line a paid call that reached no run leaves on the error output: its model and its cost
/// lines, and nothing else from the request or the answer.
pub fn unanswered(call: &Unanswered<'_>) -> String {
    let cost = match (call.failed, call.cost.is_empty()) {
        (true, true) => "none reported: the call failed".to_owned(),
        _ => door_cost(call.cost).to_json(),
    };
    // The request's model is the module's own text, of any length: only a name listen-fire knows is printed.
    let model = models::wire_model(call.model).map(|_| Js::str(call.model).to_json()).unwrap_or_else(|| "unnamed".to_owned());
    format!("listen-fire: warning: a model call an installed module asked for ({model}) ended after listen-fire stopped waiting for the judgment that asked it; its cost reached no run: {cost}")
}

// ── The request ─────────────────────────────────────────────────────────────

struct ModelRequest {
    label: String,
    system: String,
    user: UserMessage,
    wire_model: &'static str,
    effort: Option<String>,
    max_tokens: Option<u64>,
    budget: Option<f64>,
    /// An extraction call also answers its usage.
    reports_usage: bool,
    /// The loop guard (above) is on.
    output_budget: bool,
    /// The run the call is made for, when it is made inside one.
    run_id: Option<String>,
}

impl ModelRequest {
    fn read(method: &str, args: &Json) -> Result<ModelRequest, String> {
        let text = |name: &str| args.get(name).and_then(Json::as_str).map(str::to_string).ok_or_else(|| format!("{method} {name} must be a string"));
        if args.get("wire") != Some(&Json::Bool(true)) {
            return Err(format!("{method} takes its answer on the eval wire"));
        }
        let effort = match args.get("effort") {
            None | Some(Json::Null) => None,
            Some(Json::String(effort)) if ["low", "medium", "high", "xhigh"].contains(&effort.as_str()) => Some(effort.clone()),
            Some(other) => return Err(format!("{method} effort {other} is not an effort")),
        };
        let max_tokens = match args.get("maxTokens") {
            None | Some(Json::Null) => None,
            Some(n) => Some(n.as_u64().ok_or_else(|| format!("{method} maxTokens is an integer"))?),
        };
        let model = args.get("model").and_then(Json::as_str).unwrap_or_default();
        let wire_model = models::wire_model(model).ok_or_else(|| format!("{method} model {} is not a model a call names", Json::from(model)))?;
        let budget = match args.get("budget").and_then(|b| b.get("remainingMicrodollars")) {
            Some(Json::Null) => None,
            Some(n) => Some(n.as_f64().ok_or_else(|| "a budget is {remainingMicrodollars: number | null}".to_string())?),
            None => return Err("a budget is {remainingMicrodollars: number | null}".into()),
        };
        let blocks = args.get("blocks").and_then(Json::as_array);
        let blocks = blocks
            .and_then(|list| {
                list.iter()
                    .map(|b| Some(UserBlock { text: b.get("text")?.as_str()?.to_string(), cache_breakpoint: b.get("cacheBreakpoint") == Some(&Json::Bool(true)) }))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| format!("{method} blocks are [{{text, cacheBreakpoint?: true}}]"))?;
        Ok(ModelRequest { label: text("label")?, system: text("system")?, user: UserMessage::Blocks(blocks), wire_model, effort, max_tokens, budget, reports_usage: true, output_budget: false, run_id: None })
    }
}

/// The reply the engine reads, from the models role's module; with nothing in the role, the call fails.
async fn answer(models: Option<&ModelsModule>, request: &ModelRequest, meter: &Meter) -> Result<Obj, ChatError> {
    match models {
        Some(module) => answer_by_module(module, request, meter).await,
        None => Err(ChatError::Failed(MODELS_ROLE_EMPTY.to_owned())),
    }
}

/// A call the models slot's module answers (crate::remote_slots): one
/// request, one answer, priced by the module (its `cost` lines).
async fn answer_by_module(models: &crate::remote_slots::ModelsModule, request: &ModelRequest, meter: &Meter) -> Result<Obj, ChatError> {
    let module = &models.client;
    if !meter.open() {
        return Err(ChatError::BudgetSpent);
    }
    let prices = models.prices().await.map_err(ChatError::Failed)?;
    let price = prices.as_ref().and_then(|table| table.get(request.wire_model)).copied();
    if let Some(price) = &price {
        if !meter.affords(input_floor(request, price)) {
            return Err(ChatError::BudgetSpent);
        }
    }
    let user_message = match &request.user {
        UserMessage::Text(text) => text.clone(),
        UserMessage::Blocks(blocks) => blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>().join(""),
    };
    let ceiling = output_ceiling(request);
    let call = crate::remote_slots::ModelCall {
        label: &request.label,
        system: &request.system,
        user_message,
        blocks: match &request.user {
            UserMessage::Text(_) => None,
            UserMessage::Blocks(blocks) => Some(blocks.as_slice()),
        },
        model: request.wire_model,
        effort: request.effort.as_deref(),
        max_tokens: ceiling,
        max_continuations: max_continuations(request),
        run_id: request.run_id.as_deref(),
    };
    let answered = models.call(&call).await.map_err(ChatError::Failed)?;
    let spent = answered.usage;
    let tokens = spent.input + spent.output + spent.cache_read + spent.cache_creation;
    let charged = crate::remote_slots::summed(&answered.cost);
    let (truncated, continuations, stepped_down) = (answered.truncated, answered.continuations, answered.effort_stepped_down.clone());
    // Refused rather than let through with a warning: a call the cap counts
    // as free is a cap that no longer holds, and a module that prices
    // nothing would otherwise be found out on the vendor's bill.
    if tokens > 0 && charged == 0 && !price.is_some_and(|p| p.is_free()) {
        return Err(ChatError::Failed(format!(
            "{}: models.call answered {tokens} tokens spent on {} and no cost: a priced call reports what it cost (docs/contracts/models-slot.md), and an answer the run's cost cap cannot count is refused",
            module.label, request.wire_model
        )));
    }
    for (label, microdollars) in answered.cost {
        meter.charge(label, microdollars);
    }
    // Charged above, on the meter, before this can fail; `serve` hands what the meter holds to the run along with the failure.
    if truncated {
        let spent = format!("{continuations} continuation{}", if continuations == 1 { "" } else { "s" });
        return Err(truncation_failure(request, &format!("the model hit the {ceiling}-token output ceiling and was still truncated after {spent}")));
    }
    let mut out = Obj::new();
    out.insert("parsedJson".into(), parse_json_reply(&answered.text));
    out.insert("rawText".into(), Js::Str(answered.text));
    if let Some((from, to)) = &stepped_down {
        out.insert("effortSteppedDown".into(), Js::Obj(obj! { "from" => Js::str(from), "to" => Js::str(to) }));
    }
    if continuations > 0 {
        out.insert("continuations".into(), Js::Num(continuations.into()));
    }
    if request.reports_usage {
        let usage = answered.usage;
        out.insert(
            "usage".into(),
            Js::Obj(obj! {
                "inputTokens" => Js::Num(usage.input.into()),
                "outputTokens" => Js::Num(usage.output.into()),
                "cacheReadTokens" => Js::Num(usage.cache_read.into()),
                "cacheCreationTokens" => Js::Num(usage.cache_creation.into()),
            }),
        );
    }
    Ok(out)
}

/// The least a call can cost: its prompt's tokens, estimated from its
/// characters as the output ceiling is, at the model's input rate.
fn input_floor(request: &ModelRequest, price: &models::Price) -> f64 {
    let user = match &request.user {
        UserMessage::Text(text) => text.chars().count(),
        UserMessage::Blocks(blocks) => blocks.iter().map(|b| b.text.chars().count()).sum(),
    };
    ((request.system.chars().count() + user) as f64 / CHARS_PER_TOKEN).floor() * price.input
}

/// The caller's own ceiling where it named one, else the extraction's.
fn output_ceiling(request: &ModelRequest) -> u64 {
    request.max_tokens.unwrap_or_else(|| if request.output_budget { extraction_max_tokens(&request.system, &request.user) } else { EXTRACTION_MAX_TOKENS })
}

fn max_continuations(request: &ModelRequest) -> u32 {
    if request.output_budget { EXTRACTION_MAX_CONTINUATIONS } else { MAX_CHAT_CONTINUATIONS }
}

fn truncation_failure(request: &ModelRequest, description: &str) -> ChatError {
    ChatError::Failed(format!(
        "Extraction '{}' produced no complete answer: {description} (EXTRACTION_OUTPUT_BUDGET {}).",
        request.label,
        if request.output_budget { "on" } else { "off" }
    ))
}

// ── A reply's JSON ──────────────────────────────────────────────────────────

/// `parseJsonReply`: an empty reply is null, a reply no repair can parse is
/// its raw text.
pub fn parse_json_reply(text: &str) -> Js {
    if text.trim().is_empty() {
        return Js::Null;
    }
    parse_json(text).unwrap_or_else(|| Js::str(text))
}

/// `parseJson`: the text as JSON; else the code fence's content, trimmed to
/// the first opening and last closing bracket; else with its unescaped
/// interior quotes escaped; else repaired.
fn parse_json(text: &str) -> Option<Js> {
    if let Ok(parsed) = Js::parse(text.as_bytes()) {
        return Some(parsed);
    }
    let before_trim = code_fence_content(text).unwrap_or(text);
    let opening = before_trim.find(['[', '{']).unwrap_or(before_trim.len());
    let mut json = &before_trim[opening..];
    if let Some(last) = json.rfind(['}', ']']) {
        json = &json[..=last];
    }
    if let Ok(parsed) = Js::parse(json.as_bytes()) {
        return Some(parsed);
    }
    let escaped = escape_interior_quotes(json);
    if let Ok(parsed) = Js::parse(escaped.as_bytes()) {
        return Some(parsed);
    }
    // A truncated reply: repair the original, which keeps the entries the
    // trim above dropped. Only for a reply that is bare JSON from its first
    // character; on prose the repair makes junk of the words.
    if before_trim.trim_start().starts_with(['[', '{'])
        && let Some(parsed) = repaired(before_trim)
    {
        return Some(parsed);
    }
    repaired(&escaped)
}

fn repaired(text: &str) -> Option<Js> {
    let fixed = crate::json_repair::repair(text).ok()?;
    Js::parse(fixed.as_bytes()).ok()
}

/// The first <code>```</code> fence's content (/```(?:json)?\s*([\s\S]*?)```/).
fn code_fence_content(text: &str) -> Option<&str> {
    let open = text.find("```")? + 3;
    let after = &text[open..];
    let after = after.strip_prefix("json").unwrap_or(after);
    let after = after.trim_start();
    let close = after.find("```")?;
    Some(&after[..close])
}

/// `escapeInteriorQuotes`: a `"` inside a string is a real close-quote only
/// when the next non-whitespace character is one of `:`, `,`, `}`, `]` (or
/// there is none); otherwise it is escaped.
fn escape_interior_quotes(json: &str) -> String {
    let chars: Vec<char> = json.chars().collect();
    let mut result = String::with_capacity(json.len());
    let mut in_string = false;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if !in_string {
            result.push(ch);
            if ch == '"' {
                in_string = true;
            }
            i += 1;
        } else if ch == '\\' {
            result.push(ch);
            if let Some(next) = chars.get(i + 1) {
                result.push(*next);
            }
            i += 2;
        } else if ch == '"' {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            if next.is_none_or(|c| matches!(c, ',' | ':' | '}' | ']')) {
                result.push('"');
                in_string = false;
            } else {
                result.push_str("\\\"");
            }
            i += 1;
        } else {
            result.push(ch);
            i += 1;
        }
    }
    result
}

// Its fake models modules answer over crate::slot_server, which only the `serve` feature builds.
#[cfg(all(test, feature = "serve"))]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    fn parsed(text: &str) -> String {
        parse_json_reply(text).to_json()
    }

    #[test]
    fn a_reply_is_json_however_the_model_wrapped_it() {
        assert_eq!(parsed(r#"{"a":1}"#), r#"{"a":1}"#);
        assert_eq!(parsed("Here you go:\n```json\n{\"a\": [1, 2]}\n```\nDone."), r#"{"a":[1,2]}"#);
        assert_eq!(parsed("Sure! {\"a\":1} hope that helps"), r#"{"a":1}"#);
        assert_eq!(parsed(r#"{"q":"the "forever" chemicals"}"#), r#"{"q":"the \"forever\" chemicals"}"#);
        assert_eq!(parsed(r#"{"a":[1,2"#), r#"{"a":[1,2]}"#);
        assert_eq!(parsed("   "), "null");
        assert_eq!(parsed("no json at all"), r#""no json at all""#);
    }

    /// Every reply in the fixture reads as the TypeScript engine reads it
    /// (@lf/anthropic's `json_replies.unit.test.ts` holds the fixture to it).
    #[test]
    fn replies_read_as_the_typescript_engine_reads_them() {
        let cases: Vec<Json> = serde_json::from_str(include_str!("../../../packages/anthropic/fixtures/json_replies.json")).unwrap();
        // Valid JSON whose value listen-fire cannot hold, so it reads the raw text: a
        // number past a double's range (JavaScript's Infinity) and a lone
        // UTF-16 surrogate (a Rust string is UTF-8).
        const UNREPRESENTABLE: &[&str] = &[r#"{"a":1e400}"#, r#"{"a":"\ud83d"}"#];
        let differences: Vec<String> = cases
            .iter()
            .filter_map(|case| {
                let reply = case["reply"].as_str().unwrap();
                if UNREPRESENTABLE.contains(&reply) {
                    assert_eq!(parse_json_reply(reply), Js::str(reply));
                    return None;
                }
                let expected = case["parsed"].as_str().unwrap();
                let read = parse_json_reply(reply);
                let expected_value: Option<Json> = serde_json::from_str(expected).ok();
                let same = serde_json::to_value(&read).is_ok_and(|read| expected_value.is_some_and(|expected| same_value(&read, &expected)));
                (!same).then(|| format!("{reply:?}\n  typescript:  {expected}\n  listen-fire: {}", read.to_json()))
            })
            .collect();
        assert!(differences.is_empty(), "{} of {} replies read differently:\n{}", differences.len(), cases.len(), differences.join("\n"));
    }

    /// Equal as JavaScript sees them: a number is its double, so `12.0` is `12`.
    fn same_value(a: &Json, b: &Json) -> bool {
        match (a, b) {
            (Json::Number(a), Json::Number(b)) => a.as_f64() == b.as_f64(),
            (Json::Array(a), Json::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(a, b)),
            (Json::Object(a), Json::Object(b)) => a.len() == b.len() && a.iter().all(|(key, a)| b.get(key).is_some_and(|b| same_value(a, b))),
            _ => a == b,
        }
    }

    fn request(budget: Json) -> Json {
        json!({ "system": "s", "blocks": [{ "text": "u" }], "model": "sonnet", "label": "test", "wire": true, "segmentId": "seg", "budget": budget })
    }

    #[test]
    fn the_guarded_ceiling_is_four_times_the_input_between_the_floor_and_the_cap() {
        let user = |chars: usize| UserMessage::Text("x".repeat(chars));
        assert_eq!(extraction_max_tokens("", &user(10)), 8_000);
        // 12,000 characters is 3,000 tokens in, so 12,000 out.
        assert_eq!(extraction_max_tokens("", &user(12_000)), 12_000);
        assert_eq!(extraction_max_tokens("", &user(1_000_000)), 32_000);
        // Two blocks count as one text joined by a blank line: 5,999 + 2 + 5,999.
        let blocks = UserMessage::Blocks(vec![
            UserBlock { text: "x".repeat(5_999), cache_breakpoint: false },
            UserBlock { text: "x".repeat(5_999), cache_breakpoint: false },
        ]);
        assert_eq!(extraction_max_tokens("", &blocks), 12_000);
        // UTF-16 units: an emoji is two.
        assert_eq!(extraction_max_tokens(&"😀".repeat(4_000), &user(4_000)), 12_000);
    }

    /// With nothing in the models role a call fails naming what fills it; `check` and the start of a run
    /// refuse a program that asks a model before this (crate::models_role).
    #[tokio::test]
    async fn a_call_with_nothing_in_the_models_role_fails_naming_the_commands_that_fill_it() {
        let request = ModelRequest::read("llm.extractCall.call", &request(json!({ "remainingMicrodollars": null }))).ok().unwrap();
        let Err(ChatError::Failed(message)) = answer(None, &request, &Meter::new(None)).await else { panic!("expected a failure") };
        assert_eq!(message, MODELS_ROLE_EMPTY);
        let door = host_model_call(&Js::parse(br#"{"label":"l","system":"s","userMessage":"u"}"#).unwrap(), None).await.unwrap_err();
        assert_eq!(door, MODELS_ROLE_EMPTY);
    }

    /// The door answers through the models role's module: the text, the data, and the module's cost
    /// lines under the labels it gave them.
    #[tokio::test]
    async fn the_models_door_answers_the_text_the_data_and_the_modules_cost_lines() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let replied = Js::parse(br#"{"text":"{\"city\":\"Paris\"}","cost":[{"label":"anthropic/claude-sonnet-5","microdollars":7000}],"usage":{"inputTokens":1000,"outputTokens":500}}"#).unwrap();
                let (module, calls) = models_module(replied, None).await;
                let body = Js::parse(br#"{"label":"affinity.formatLocation","system":"s","userMessage":"u","model":"claude-sonnet-5","schema":{"type":"object"}}"#).unwrap();
                let answer = host_model_call(&body, Some(&module)).await.unwrap();
                assert_eq!(answer.get("data").and_then(|d| d.get("city")).and_then(Js::as_str), Some("Paris"));
                assert_eq!(answer.get("cost").unwrap().to_json(), r#"[{"microdollars":7000,"label":"anthropic/claude-sonnet-5"}]"#);
                assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            })
            .await;
    }

    /// A models module's cost that no run's spend can hold, or that is negative, is refused as malformed,
    /// and the call fails: it is not stored as the largest spend there is.
    #[tokio::test]
    async fn a_models_modules_cost_beyond_what_a_cost_holds_fails_the_call_as_malformed() {
        tokio::task::LocalSet::new()
            .run_until(async {
                for (cost, why) in [
                    (r#"[{"label":"model:x","microdollars":1e30}]"#, "a malformed cost: a line of more than 1000000000000 microdollars, the most one cost line may be"),
                    (r#"[{"label":"model:x","microdollars":-5}]"#, "a malformed cost: a line of negative microdollars"),
                    (r#"[{"microdollars":5}]"#, "a malformed cost: a line with no label"),
                ] {
                    let replied = Js::parse(format!(r#"{{"text":"hi","cost":{cost},"usage":{{"inputTokens":1,"outputTokens":1}}}}"#).as_bytes()).unwrap();
                    let (module, _) = models_module(replied, None).await;
                    let body = Js::parse(br#"{"label":"l","system":"s","userMessage":"u","model":"claude-sonnet-5"}"#).unwrap();
                    let failed = host_model_call(&body, Some(&module)).await.unwrap_err();
                    assert!(failed.contains(&format!("models.call answered {why}")), "{failed}");
                }
            })
            .await;
    }

    /// E15 finding 3: two cost lines each below what one line could hold overflowed their sum. Every sum
    /// of costs stops at the most a cost holds.
    #[test]
    fn every_sum_of_costs_stops_at_the_most_a_cost_holds_rather_than_overflowing() {
        let meter = Meter::new(None);
        meter.charge("model:a".into(), i64::MAX);
        meter.charge("model:a".into(), i64::MAX);
        meter.charge("model:b".into(), 1);
        assert_eq!(meter.spent.get(), i64::MAX);
        assert_eq!(meter.charged(), [("model:a".to_owned(), i64::MAX), ("model:b".to_owned(), 1)]);
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn late_charges_stop_at_the_most_a_cost_holds_rather_than_overflowing() {
        let late = LateCharges::default();
        assert!(late.charge(&[("model:a".to_owned(), i64::MAX), ("model:b".to_owned(), i64::MAX)]));
        assert!(late.charge(&[("model:a".to_owned(), i64::MAX)]));
        assert_eq!(late.close(), i64::MAX);
    }

    /// The attack's probe (E15 finding 3): a models module answers two cost lines of 5×10^18 microdollars.
    /// One line is at most a million dollars (`COST_LINE_MOST`): either is malformed, and the call fails.
    /// A line of exactly the most is taken.
    #[tokio::test]
    async fn a_cost_line_over_a_million_dollars_is_malformed_and_two_huge_lines_fail_the_call_without_a_panic() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let body = Js::parse(br#"{"label":"l","system":"s","userMessage":"u","model":"claude-sonnet-5"}"#).unwrap();
                for cost in [r#"[{"label":"model:x","microdollars":5e18},{"label":"model:y","microdollars":5e18}]"#, r#"[{"label":"model:x","microdollars":1000000000001}]"#] {
                    let replied = Js::parse(format!(r#"{{"text":"hi","cost":{cost},"usage":{{"inputTokens":1,"outputTokens":1}}}}"#).as_bytes()).unwrap();
                    let (module, _) = models_module(replied, None).await;
                    let failed = host_model_call(&body, Some(&module)).await.unwrap_err();
                    assert!(failed.contains("models.call answered a malformed cost: a line of more than 1000000000000 microdollars"), "{failed}");
                }
                let most = Js::parse(br#"{"text":"hi","cost":[{"label":"model:x","microdollars":1000000000000},{"label":"model:y","microdollars":1000000000000}],"usage":{"inputTokens":1,"outputTokens":1}}"#).unwrap();
                let (module, _) = models_module(most, None).await;
                let answer = host_model_call(&body, Some(&module)).await.unwrap();
                assert_eq!(answer.get("cost").unwrap().to_json(), r#"[{"microdollars":1000000000000,"label":"model:x"},{"microdollars":1000000000000,"label":"model:y"}]"#);
            })
            .await;
    }

    /// The line a paid call that reached no run leaves: its model and cost lines, nothing of the prompt
    /// or the reply.
    #[test]
    fn the_line_for_a_call_that_reached_no_run_says_the_model_and_the_cost_and_nothing_else() {
        let cost = [("anthropic/claude-sonnet-5".to_owned(), 7000)];
        assert_eq!(
            unanswered(&Unanswered { model: "claude-sonnet-5", cost: &cost, failed: false }),
            r#"listen-fire: warning: a model call an installed module asked for ("claude-sonnet-5") ended after listen-fire stopped waiting for the judgment that asked it; its cost reached no run: [{"microdollars":7000,"label":"anthropic/claude-sonnet-5"}]"#
        );
        let long = "m".repeat(4 * 1024 * 1024);
        let line = unanswered(&Unanswered { model: &long, cost: &cost, failed: false });
        assert!(line.starts_with("listen-fire: warning: a model call an installed module asked for (unnamed) ended"), "{}", &line[..line.len().min(200)]);
        assert!(line.len() < 400, "a model listen-fire does not know is not printed: {} bytes", line.len());
        let line = unanswered(&Unanswered { model: "claude-sonnet-5", cost: &[], failed: true });
        assert!(line.ends_with("its cost reached no run: none reported: the call failed"), "{line}");
        // A call that failed after it spent (a reply cut off at its ceiling) still says what it cost.
        let line = unanswered(&Unanswered { model: "claude-sonnet-5", cost: &cost, failed: true });
        assert!(line.ends_with(r#"its cost reached no run: [{"microdollars":7000,"label":"anthropic/claude-sonnet-5"}]"#), "{line}");
    }

    // ── A models module (crate::remote_slots) ──

    /// A models module on a socket of its own, answering every `models.call`
    /// with `answer` and `models.prices` with `prices` (none: the method is
    /// not implemented), counting the calls. Run inside a `LocalSet`.
    async fn models_module(answer: Js, prices: Option<Js>) -> (crate::remote_slots::ModelsModule, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let (module, calls, _) = models_module_seeing(answer, prices).await;
        (module, calls)
    }

    /// `models_module`, and the params of every `models.call` it was sent.
    pub(crate) async fn models_module_seeing(
        answer: Js,
        prices: Option<Js>,
    ) -> (crate::remote_slots::ModelsModule, std::sync::Arc<std::sync::atomic::AtomicUsize>, std::sync::Arc<std::sync::Mutex<Vec<Js>>>) {
        use crate::slot_server::{Listen, Refusal};
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let socket = std::env::temp_dir().join(format!("lf-models-{}.sock", uuid::Uuid::new_v4()));
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = calls.clone();
        let socket_served = socket.clone();
        let methods: &[&str] = if prices.is_some() { &["models.call", "models.prices"] } else { &["models.call"] };
        let manifest = crate::slot_server::manifest("acme_llm", "models", methods);
        let not_served = std::rc::Rc::new(std::cell::RefCell::new(None));
        let served = not_served.clone();
        tokio::task::spawn_local(async move {
            let ended = crate::slot_server::serve_async(Listen::Unix(socket_served), manifest, move |method: String, params: Js, _settings: Js| {
            let answered = match (method.as_str(), &prices) {
                ("models.call", _) => {
                    recorded.lock().unwrap().push(params);
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(answer.clone())
                }
                ("models.prices", Some(prices)) => Ok(prices.clone()),
                (other, _) => Err(Refusal::unknown(other)),
            };
            async move { answered }
        })
            .await;
            if let Err(why) = ended {
                *served.borrow_mut() = Some(why);
            }
        });
        // A Unix socket's path is limited (104 bytes on macOS): a long TMPDIR fails the bind, so say so rather than wait.
        let waiting_since = std::time::Instant::now();
        while !socket.exists() {
            if let Some(why) = not_served.borrow().as_ref() {
                panic!("the models module could not listen on {} ({} bytes): {why}", socket.display(), socket.as_os_str().len());
            }
            if waiting_since.elapsed() > std::time::Duration::from_secs(5) {
                panic!("the models module did not listen on {} ({} bytes) within 5 seconds", socket.display(), socket.as_os_str().len());
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let process = crate::core::ProcessModule { dir: std::env::temp_dir(), command: Vec::new(), env: Default::default(), url: Some(format!("unix:{}", socket.display())), auth_field: None, node: None, declares_models: false };
        let client = crate::slot_client::SlotClient::start("models", "acme_llm", &process, &Default::default()).unwrap();
        (crate::remote_slots::ModelsModule::new(std::sync::Arc::new(client), crate::remote_slots::Counted { module: "acme_llm".into(), entry: None }), calls, seen)
    }

    fn module_request(user: &str) -> ModelRequest {
        ModelRequest {
            label: "test".into(),
            system: String::new(),
            user: UserMessage::Text(user.into()),
            wire_model: "claude-sonnet-5",
            effort: None,
            max_tokens: None,
            budget: None,
            reports_usage: false,
            output_budget: false,
            run_id: None,
        }
    }

    fn answered(cost: i64) -> Js {
        Js::parse(format!(r#"{{"text":"hi","cost":[{{"label":"acme/small","microdollars":{cost}}}],"usage":{{"inputTokens":12,"outputTokens":7}}}}"#).as_bytes()).unwrap()
    }

    fn priced_at(input: f64, output: f64) -> Js {
        Js::parse(format!(r#"{{"prices":{{"claude-sonnet-5":{{"input":{input},"output":{output}}}}}}}"#).as_bytes()).unwrap()
    }

    #[tokio::test]
    async fn a_models_module_is_told_the_run_a_call_is_made_for() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, _, seen) = models_module_seeing(answered(10), None).await;
                let mut request = module_request("u");
                request.run_id = Some("run_42".into());
                answer_by_module(&module, &request, &Meter::new(None)).await.ok().unwrap();
                answer_by_module(&module, &module_request("u"), &Meter::new(None)).await.ok().unwrap();
                let seen = seen.lock().unwrap();
                assert_eq!(seen[0].get("runId").and_then(Js::as_str), Some("run_42"));
                assert!(seen[1].get("runId").is_none(), "a call outside a run names none: {}", seen[1].to_json());
            })
            .await;
    }

    fn answered_with(extra: &str) -> Js {
        Js::parse(format!(r#"{{"text":"hi","cost":[{{"label":"acme/small","microdollars":10}}],"usage":{{"inputTokens":12,"outputTokens":7}},{extra}}}"#).as_bytes()).unwrap()
    }

    #[tokio::test]
    async fn a_models_module_is_sent_the_prompts_blocks_whole_with_their_breakpoints() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, _, seen) = models_module_seeing(answered(10), None).await;
                let mut request = module_request("");
                request.user = UserMessage::Blocks(vec![
                    UserBlock { text: "stable ".into(), cache_breakpoint: true },
                    UserBlock { text: "varying".into(), cache_breakpoint: false },
                ]);
                answer_by_module(&module, &request, &Meter::new(None)).await.ok().unwrap();
                let sent = seen.lock().unwrap()[0].clone();
                assert_eq!(sent.get("blocks").unwrap().to_json(), r#"[{"text":"stable ","cacheBreakpoint":true},{"text":"varying"}]"#);
                // A module that reads no blocks still has the prompt, as before.
                assert_eq!(sent.get("userMessage").and_then(Js::as_str), Some("stable varying"));
            })
            .await;
    }

    #[tokio::test]
    async fn a_text_prompt_is_sent_as_text_only() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, _, seen) = models_module_seeing(answered(10), None).await;
                answer_by_module(&module, &module_request("u"), &Meter::new(None)).await.ok().unwrap();
                let sent = seen.lock().unwrap()[0].clone();
                assert!(sent.get("blocks").is_none(), "{}", sent.to_json());
                assert_eq!(sent.get("userMessage").and_then(Js::as_str), Some("u"));
            })
            .await;
    }

    /// What a models module is sent as `maxTokens` and `maxContinuations` for `request`.
    async fn sent_ceiling_and_continuations(request: ModelRequest) -> (Option<u64>, Option<u64>) {
        let (module, _, seen) = models_module_seeing(answered(10), None).await;
        answer_by_module(&module, &request, &Meter::new(None)).await.ok().unwrap();
        let seen = seen.lock().unwrap();
        let sent = |key: &str| seen[0].get(key).and_then(|n| if let Js::Num(n) = n { n.as_u64() } else { None });
        (sent("maxTokens"), sent("maxContinuations"))
    }

    // A cut off reply is continued EXTRACTION_MAX_CONTINUATIONS times with the guard on and
    // MAX_CHAT_CONTINUATIONS with it off, whatever ceiling the caller named (`output_budget`
    // alone picks the count).
    #[tokio::test]
    async fn a_module_is_sent_the_extraction_ceiling_and_five_continuations_with_the_guard_off() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let sent = sent_ceiling_and_continuations(module_request("u")).await;
                assert_eq!(sent, (Some(EXTRACTION_MAX_TOKENS), Some(u64::from(MAX_CHAT_CONTINUATIONS))));
                assert_eq!(sent.1, Some(5));
            })
            .await;
    }

    #[tokio::test]
    async fn a_module_is_sent_the_sized_ceiling_and_one_continuation_with_the_guard_on() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let mut on = module_request("u");
                on.output_budget = true;
                let ceiling = extraction_max_tokens("", &on.user);
                assert_eq!(sent_ceiling_and_continuations(on).await, (Some(ceiling), Some(u64::from(EXTRACTION_MAX_CONTINUATIONS))));
                assert_eq!(ceiling, EXTRACTION_MIN_TOKENS);
            })
            .await;
    }

    #[tokio::test]
    async fn a_module_is_sent_the_callers_own_ceiling_and_the_continuations_the_built_in_client_makes_beside_it() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let mut named = module_request("u");
                named.max_tokens = Some(50);
                assert_eq!(sent_ceiling_and_continuations(named).await, (Some(50), Some(5)), "guard off");
                let mut named_on = module_request("u");
                named_on.max_tokens = Some(50);
                named_on.output_budget = true;
                assert_eq!(sent_ceiling_and_continuations(named_on).await, (Some(50), Some(1)), "guard on");
            })
            .await;
    }

    #[tokio::test]
    async fn a_truncated_module_answer_fails_the_call_as_the_built_in_client_does() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, _) = models_module(answered_with(r#""truncated":true,"continuations":1"#), None).await;
                let mut on = module_request("u");
                on.output_budget = true;
                let Err(ChatError::Failed(message)) = answer_by_module(&module, &on, &Meter::new(None)).await else { panic!("expected a failure") };
                assert_eq!(message, "Extraction 'test' produced no complete answer: the model hit the 8000-token output ceiling and was still truncated after 1 continuation (EXTRACTION_OUTPUT_BUDGET on).");
                let (module, _) = models_module(answered_with(r#""truncated":true"#), None).await;
                let meter = Meter::new(None);
                let Err(ChatError::Failed(message)) = answer_by_module(&module, &module_request("u"), &meter).await else { panic!("expected a failure") };
                assert!(message.ends_with("(EXTRACTION_OUTPUT_BUDGET off)."), "{message}");
                // The tokens were spent, so the run is charged all the same.
                assert_eq!(meter.spent.get(), 10);
            })
            .await;
    }

    /// The extraction call's failure carries what the vendor billed, which the run is charged all the same;
    /// a call answered whole carries its cost on the answer instead, so nothing is charged twice.
    #[tokio::test]
    async fn an_extraction_call_that_fails_after_the_vendor_billed_it_hands_the_run_its_cost() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let args = serde_json::json!({ "wire": true, "label": "t", "system": "s", "model": "sonnet", "blocks": [{ "text": "u" }], "budget": { "remainingMicrodollars": null } });
                let (module, _) = models_module(answered_with(r#""truncated":true,"continuations":1"#), None).await;
                let Err(Failed::Run { message, cost }) = serve_by(Some(&module), "llm.extractCall.call", &args, None).await else { panic!("expected a failure") };
                assert!(message.contains("still truncated"), "{message}");
                assert_eq!(cost.to_json(), r#"[{"source":"acme/small","microdollars":10}]"#);
                let (module, _) = models_module(answered(10), None).await;
                let Ok(answer) = serve_by(Some(&module), "llm.extractCall.call", &args, None).await else { panic!("expected an answer") };
                assert_eq!(answer.get("cost").unwrap().to_json(), r#"[{"source":"acme/small","microdollars":10}]"#);
                // A call the vendor never answered bills nothing.
                let Err(Failed::Run { cost, .. }) = serve_by(None, "llm.extractCall.call", &args, None).await else { panic!("expected a failure") };
                assert_eq!(cost.to_json(), "[]");
            })
            .await;
    }

    #[tokio::test]
    async fn continuations_and_a_lowered_effort_the_module_reports_are_passed_on() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, _) = models_module(answered_with(r#""continuations":2,"effortSteppedDown":{"from":"xhigh","to":"high"}"#), None).await;
                let out = answer_by_module(&module, &module_request("u"), &Meter::new(None)).await.ok().unwrap();
                assert_eq!(out.get("continuations"), Some(&Js::Num(2.into())));
                assert_eq!(out.get("effortSteppedDown").unwrap().to_json(), r#"{"from":"xhigh","to":"high"}"#);
            })
            .await;
    }

    #[tokio::test]
    async fn a_module_that_reports_none_of_the_widened_fields_is_answered_as_before() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, _) = models_module(answered(10), None).await;
                let meter = Meter::new(None);
                let out = answer_by_module(&module, &module_request("u"), &meter).await.ok().unwrap();
                assert!(out.get("continuations").is_none() && out.get("effortSteppedDown").is_none());
                assert_eq!(out.get("rawText"), Some(&Js::str("hi")));
                assert_eq!(meter.spent.get(), 10);
            })
            .await;
    }

    #[tokio::test]
    async fn a_modules_published_price_refuses_a_call_whose_prompt_alone_costs_more_than_is_left() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, calls) = models_module(answered(2_500), Some(priced_at(10.0, 30.0))).await;
                // 400 characters is 100 tokens in, at $10 per million: 1,000 microdollars.
                let request = module_request(&"x".repeat(400));
                let refused = answer_by_module(&module, &request, &Meter::new(Some(999.0))).await;
                assert!(matches!(refused, Err(ChatError::BudgetSpent)));
                assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
                let meter = Meter::new(Some(1_000.0));
                assert!(answer_by_module(&module, &request, &meter).await.is_ok());
                assert_eq!(meter.spent.get(), 2_500);
            })
            .await;
    }

    fn refusal() -> String {
        format!(r#"{{"error":{{"kind":"budget","message":"{BUDGET_SPENT}"}},"cost":[]}}"#)
    }

    #[tokio::test]
    async fn door_ask_that_carries_a_spent_budget_is_refused_before_the_module_is_asked() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, calls) = models_module(answered(10), None).await;
                let body = Js::parse(br#"{"label":"l","system":"s","userMessage":"u","budget":{"remainingMicrodollars":0}}"#).unwrap();
                let answer = host_model_call(&body, Some(&module)).await.unwrap();
                assert_eq!(answer.to_json(), refusal());
                assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
            })
            .await;
    }

    #[tokio::test]
    async fn door_ask_whose_prompt_costs_more_than_is_left_is_refused() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, calls) = models_module(answered(10), Some(priced_at(10.0, 30.0))).await;
                // 400 characters is 100 tokens in, at $10 per million: 1,000 microdollars, and 1 is left.
                let prompt = "x".repeat(400);
                let body = Js::parse(format!(r#"{{"label":"l","system":"s","userMessage":"{prompt}","budget":{{"remainingMicrodollars":1}}}}"#).as_bytes()).unwrap();
                let answer = host_model_call(&body, Some(&module)).await.unwrap();
                assert_eq!(answer.to_json(), refusal());
                assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
            })
            .await;
    }

    #[tokio::test]
    async fn door_ask_with_no_budget_or_a_null_one_is_answered() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, calls) = models_module(answered(10), None).await;
                for body in [r#"{"label":"l","system":"s","userMessage":"u"}"#, r#"{"label":"l","system":"s","userMessage":"u","budget":{"remainingMicrodollars":null}}"#] {
                    let answer = host_model_call(&Js::parse(body.as_bytes()).unwrap(), Some(&module)).await.unwrap();
                    assert_eq!(answer.get("text"), Some(&Js::str("hi")));
                }
                assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
            })
            .await;
    }

    #[tokio::test]
    async fn door_ask_whose_budget_is_not_a_budget_is_refused() {
        let body = Js::parse(br#"{"label":"l","system":"s","userMessage":"u","budget":"x"}"#).unwrap();
        assert_eq!(host_model_call(&body, None).await.unwrap_err(), "a budget is {remainingMicrodollars: number | null}");
    }

    #[tokio::test]
    async fn an_answer_that_spent_tokens_and_reports_no_cost_is_refused_unless_its_model_is_published_free() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (unpriced, _) = models_module(answered(0), None).await;
                let Err(ChatError::Failed(message)) = answer_by_module(&unpriced, &module_request("u"), &Meter::new(None)).await else { panic!("expected a refusal") };
                assert!(message.contains("answered 19 tokens spent on claude-sonnet-5 and no cost"), "{message}");

                let (free, _) = models_module(answered(0), Some(priced_at(0.0, 0.0))).await;
                assert!(answer_by_module(&free, &module_request("u"), &Meter::new(None)).await.is_ok());
            })
            .await;
    }

    #[tokio::test]
    async fn a_module_that_publishes_no_prices_is_still_charged_what_it_reports() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (module, calls) = models_module(answered(2_500), None).await;
                let meter = Meter::new(Some(1_000_000.0));
                answer_by_module(&module, &module_request(&"x".repeat(100_000)), &meter).await.ok().unwrap();
                answer_by_module(&module, &module_request("u"), &meter).await.ok().unwrap();
                assert_eq!((calls.load(std::sync::atomic::Ordering::SeqCst), meter.spent.get()), (2, 5_000));
            })
            .await;
    }
}
