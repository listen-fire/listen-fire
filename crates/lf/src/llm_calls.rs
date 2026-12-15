//! The engine's model requests, answered: `llm.extractCall.call` (the
//! extraction call's, its prompt as blocks with cache breakpoints); the judge's
//! `llm.arbitrateEntities` needs no model client (crate::remote_slots::judged).
//! As @lf/anthropic's `llm_clients.ts` and
//! movement-engine's `metered.ts` make them: each call runs under its request's
//! budget, is priced from the shared price table and answers what it spent, and
//! a call refused past its budget answers the refusal as data.

use std::cell::{Cell, RefCell};

use serde_json::Value as Json;

use crate::anthropic::{ChatError, ChatOptions, ChatReply, MAX_CHAT_CONTINUATIONS, Provider, UserBlock, UserMessage};
use crate::json::{Js, Obj};
use crate::models::{self, TokenCounts};
use crate::obj;
use crate::secrets::Credentials;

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

const BUDGET_SPENT: &str = "this run's cost budget is spent: the priced call was refused before it started";

/// Why a request was not answered.
pub enum Failed {
    /// The request itself is malformed: a fault in the caller, not the run's.
    Fault(String),
    /// The call failed; the run fails with this message.
    Run(String),
}

/// Serve one `llm` request of the engine.
/// `run_id`: the run the request is made inside, which a models module is told.
pub async fn serve(label: &str, args: &Json, credentials: &Credentials, run_id: Option<&str>) -> Result<Js, Failed> {
    serve_guarded(label, args, credentials, Guarded { output_budget: output_budget_on(), run_id }).await
}

struct Guarded<'a> {
    output_budget: bool,
    run_id: Option<&'a str>,
}

async fn serve_guarded(label: &str, args: &Json, credentials: &Credentials, guarded: Guarded<'_>) -> Result<Js, Failed> {
    match label {
        "llm.extractCall.call" => {
            let mut request = ModelRequest::read(label, args).map_err(Failed::Fault)?;
            request.output_budget = guarded.output_budget;
            request.run_id = guarded.run_id.map(str::to_string);
            let meter = Meter::new(request.budget);
            let answered = answer(&request, credentials, &meter).await;
            match answered {
                Ok(mut answer) => {
                    answer.insert("cost".into(), meter.lines());
                    Ok(Js::Obj(answer))
                }
                Err(ChatError::BudgetSpent) => Ok(refused(&meter)),
                Err(ChatError::Failed(message)) => Err(Failed::Run(message)),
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
        self.spent.set(self.spent.get() + microdollars);
        let mut by_source = self.by_source.borrow_mut();
        match by_source.iter_mut().find(|(name, _)| *name == source) {
            Some((_, total)) => *total += microdollars,
            None => by_source.push((source, microdollars)),
        }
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
/// made by the models slot's module for a module that asked: the reply's
/// text (and, for a `schema` request, the reply read as JSON in `data`), and
/// its cost as `{ microdollars, label }` lines, for the module to report on
/// its own answer. No budget: the run that pays is charged through that answer.
pub async fn host_model_call(body: &Js, credentials: &Credentials) -> Result<Js, String> {
    let text = |name: &str| body.get(name).and_then(Js::as_str).map(str::to_string);
    let (Some(label), Some(system), Some(user)) = (text("label"), text("system"), text("userMessage")) else {
        return Err("a models door request is { label, system, userMessage, model?, effort?, maxTokens?, schema?, runId? }".into());
    };
    let model = text("model").unwrap_or_else(|| "sonnet".into());
    let wire_model = models::wire_model(&model).ok_or_else(|| format!("model {model} is not a model a call names"))?;
    // A schema is asked for in words and the reply read as JSON (the
    // TypeScript host forces a tool call instead).
    let system = match body.get("schema") {
        Some(schema) => format!("{system}\n\nAnswer with one JSON value matching this JSON schema, and nothing else:\n{}", schema.to_json()),
        None => system,
    };
    // The models slot's output ceiling (`models.call`'s `maxTokens`).
    let max_tokens = match body.get("maxTokens") {
        None | Some(Js::Null) => None,
        Some(Js::Num(n)) => Some(n.as_u64().filter(|n| *n > 0).ok_or("maxTokens: expected a positive whole number")?),
        Some(_) => return Err("maxTokens: expected a positive whole number".into()),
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
    let meter = Meter::new(None);
    let answered = answer(&request, credentials, &meter).await;
    let cost = Js::Arr(
        meter
            .by_source
            .borrow()
            .iter()
            .map(|(source, microdollars)| Js::Obj(obj! { "microdollars" => Js::Num((*microdollars).into()), "label" => Js::str(source.strip_prefix("model:").map(|m| format!("anthropic/{m}")).as_deref().unwrap_or(source)) }))
            .collect(),
    );
    let mut reply = match answered {
        Ok(reply) => reply,
        Err(ChatError::BudgetSpent) => return Err(BUDGET_SPENT.into()),
        Err(ChatError::Failed(message)) => return Err(told_to_the_asker(message, credentials)),
    };
    let mut out = Obj::new();
    out.insert("text".into(), reply.swap_remove("rawText").unwrap_or(Js::str("")));
    if body.get("schema").is_some() {
        out.insert("data".into(), reply.swap_remove("parsedJson").unwrap_or(Js::Null));
    }
    out.insert("cost".into(), cost);
    if let Some(usage) = reply.swap_remove("usage") {
        out.insert("usage".into(), usage);
    }
    Ok(Js::Obj(out))
}

/// What the module that asked is told when its call failed. The built in client's failures can carry
/// what the module must not learn: a failure to build the request quotes the models role's base
/// address, and a vendor that refuses a key may quote it in its body. So a failure that holds the
/// base address, and a 401 or 403, become fixed texts; any other keeps its words with an exact copy of
/// the key replaced. Another form of the key (masked, cut, spelled out) is not caught there.
fn told_to_the_asker(message: String, credentials: &Credentials) -> String {
    let key = models::provider_key(credentials).ok();
    if key.as_ref().and_then(|key| key.base_url.as_deref()).is_some_and(|base| !base.is_empty() && message.contains(base)) {
        return MODELS_ADDRESS_UNUSABLE.to_owned();
    }
    for status in ["401", "403"] {
        if message.strip_prefix(status).is_some_and(|rest| rest.is_empty() || rest.starts_with(' ')) {
            return format!("the models role's vendor refused its key ({status})");
        }
    }
    match key {
        Some(key) if !key.api_key.is_empty() => message.replace(&key.api_key, "[the models key]"),
        _ => message,
    }
}

/// What the module that asked is told when the models role's base address cannot be sent a request.
const MODELS_ADDRESS_UNUSABLE: &str = "the models role's base address is not one listen-fire can send a model call to (the operator's setting)";

/// The most model calls installed modules may have in flight through one door at once, whichever
/// instances asked them: a judge's instance is held to `MODEL_CALLS_PER_INSTANCE`, and an instance that
/// ends leaves its calls running while the next one asks more. An ask over the bound waits for a place;
/// the asker's own deadline bounds that wait.
#[cfg(feature = "wasm")]
pub const ASKED_CALLS_IN_FLIGHT: usize = 8;

#[cfg(feature = "wasm")]
thread_local! {
    /// The door this thread serves, for the modules it reaches (crate::kept_module::reach).
    static MODULE_ASKS: RefCell<Option<module_component::ModelsDoor>> = const { RefCell::new(None) };
}

/// Serves model asks on this thread's task set from now on, for the installed modules this thread
/// reaches: the thread that opens it awaits the judge it lends it to (`SlotClient::call_async`), so
/// it is free to serve the judge's asks while it waits.
#[cfg(feature = "wasm")]
pub fn open_module_asks(credentials: &Credentials) {
    let door = serve_module_asks(credentials.clone(), Serving::on_the_error_output(ASKED_CALLS_IN_FLIGHT));
    MODULE_ASKS.with(|asks| *asks.borrow_mut() = Some(door));
}

/// The door this thread serves, if it opened one.
#[cfg(feature = "wasm")]
pub fn module_asks() -> Option<module_component::ModelsDoor> {
    MODULE_ASKS.with(|asks| asks.borrow().clone())
}

/// How a door serves its asks: at most `in_flight` calls at once, and where a warning goes.
#[cfg(feature = "wasm")]
pub struct Serving {
    pub in_flight: usize,
    pub warn: std::rc::Rc<dyn Fn(String)>,
}

#[cfg(feature = "wasm")]
impl Serving {
    pub fn on_the_error_output(in_flight: usize) -> Serving {
        Serving { in_flight, warn: std::rc::Rc::new(|line| eprintln!("{line}")) }
    }
}

/// Serves, on this thread's task set, the model calls a module asks through `lf:module/host-models`
/// (module_component's `ModelsDoor`): each is `host_model_call`, the answer a served module's door
/// gives, made here and never on the asking module's thread, at most `in_flight` at once. An ask whose
/// module stopped waiting while it waited for a place is not made. A call whose module stopped waiting
/// once it was made runs to its end, so it holds its place under the models role's limits until the
/// vendor or the host's wait ends it; its answer, and so its cost, then reach no run, and the line
/// `unanswered` says what it cost.
#[cfg(feature = "wasm")]
pub fn serve_module_asks(credentials: Credentials, serving: Serving) -> module_component::ModelsDoor {
    let (door, mut asks) = module_component::ModelsDoor::open();
    let credentials = std::rc::Rc::new(credentials);
    let places = std::sync::Arc::new(tokio::sync::Semaphore::new(serving.in_flight));
    let warn = serving.warn;
    tokio::task::spawn_local(async move {
        while let Some(module_component::ModelAsk { request, answer }) = asks.recv().await {
            let credentials = credentials.clone();
            let places = places.clone();
            let warn = warn.clone();
            tokio::task::spawn_local(async move {
                // Held until the call ends, whoever still waits for it.
                let Ok(_place) = places.acquire_owned().await else { return };
                // Nobody would read the answer, so the paid call is not made, and the place goes back.
                if answer.is_closed() {
                    return;
                }
                let body = Js::parse(request.as_bytes());
                let answered = match &body {
                    Ok(body) => host_model_call(body, &credentials).await.map(|answer| answer.to_json()),
                    // The parser's message may quote the request.
                    Err(_) => Err("the model request is not JSON".to_owned()),
                };
                if let Err(answered) = answer.send(answered) {
                    let model = body.as_ref().ok().and_then(|body| body.get("model")).and_then(Js::as_str).unwrap_or("sonnet").to_owned();
                    warn(unanswered(&Unanswered { model: &model, answered: &answered }));
                }
            });
        }
    });
    door
}

/// A model call an installed module asked for, answered after the module stopped waiting.
pub struct Unanswered<'a> {
    /// The model the request named.
    pub model: &'a str,
    pub answered: &'a Result<String, String>,
}

/// The one line a paid call nobody waits for leaves on the error output: its model and its cost
/// lines, and nothing else from the request or the answer.
pub fn unanswered(call: &Unanswered<'_>) -> String {
    let cost = match call.answered {
        Ok(answer) => Js::parse(answer.as_bytes()).ok().and_then(|answer| answer.get("cost").map(Js::to_json)).unwrap_or_else(|| "[]".to_owned()),
        Err(_) => "none reported: the call failed".to_owned(),
    };
    // The request's model is the module's own text, of any length: only a name listen-fire knows is printed.
    let model = models::wire_model(call.model).map(|_| Js::str(call.model).to_json()).unwrap_or_else(|| "unnamed".to_owned());
    format!("listen-fire: warning: a model call an installed module asked for ({model}) ended after the module stopped waiting for it; its cost reached no run: {cost}")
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

/// The reply the engine reads: `llm_clients.ts` `makeAnthropicExtractCallClient`.
async fn answer(request: &ModelRequest, credentials: &Credentials, meter: &Meter) -> Result<Obj, ChatError> {
    if let Some(module) = crate::remote_slots::models() {
        return answer_by_module(&module, request, meter).await;
    }
    if let Some(price) = models::builtin_prices().get(request.wire_model) {
        if !meter.affords(input_floor(request, price)) {
            return Err(ChatError::BudgetSpent);
        }
    }
    let key = models::provider_key(credentials).map_err(ChatError::Failed)?;
    let provider = Provider::new(key);
    let max_tokens = output_ceiling(request);
    let options = ChatOptions {
        system: request.system.clone(),
        user: match &request.user {
            UserMessage::Text(text) => UserMessage::Text(text.clone()),
            UserMessage::Blocks(blocks) => {
                UserMessage::Blocks(blocks.iter().map(|b| UserBlock { text: b.text.clone(), cache_breakpoint: b.cache_breakpoint }).collect())
            }
        },
        model: request.wire_model.to_string(),
        max_tokens,
        effort: request.effort.clone(),
        max_continuations: max_continuations(request),
    };
    let reply = provider.chat_detailed(&options, &|| meter.open()).await;
    // Charged as the call returns, truncated or not: the tokens were spent.
    if let Ok(reply) = &reply {
        charge_to_run(meter, request.wire_model, reply.usage);
    }
    let reply = reply?;
    // A truncated body still parses and the damage would land as silently
    // nulled fields: fail loudly instead.
    if reply.truncated {
        return Err(truncation_failure(request, &describe_truncation(&reply, max_tokens)));
    }
    let mut out = Obj::new();
    out.insert("parsedJson".into(), parse_json_reply(&reply.text));
    out.insert("rawText".into(), Js::Str(reply.text.clone()));
    if let Some((from, to)) = &reply.stepped_down {
        out.insert("effortSteppedDown".into(), Js::Obj(obj! { "from" => Js::str(from), "to" => Js::str(to) }));
    }
    if reply.continuations > 0 {
        out.insert("continuations".into(), Js::Num(reply.continuations.into()));
    }
    if request.reports_usage {
        let usage = reply.usage;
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
    let charged: i64 = answered.cost.iter().map(|(_, microdollars)| microdollars).sum();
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
    // Charged first, as the built in client's is: the tokens were spent.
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

/// `chargeToRun`: the usage priced from the shared table, under `model:<wire model>`.
fn charge_to_run(meter: &Meter, wire_model: &str, usage: TokenCounts) {
    let key = format!("anthropic/{wire_model}");
    match models::cost_microdollars(&key, usage) {
        Some(microdollars) => meter.charge(format!("model:{wire_model}"), microdollars),
        None => models::warn_unpriced_once(&key),
    }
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

/// `describeTruncation`.
fn describe_truncation(reply: &ChatReply, ceiling: u64) -> String {
    let spent = format!("{} continuation{}", reply.continuations, if reply.continuations == 1 { "" } else { "s" });
    if reply.thinking_only {
        let at = reply.effort.as_deref().map(|e| format!(" at effort {e}")).unwrap_or_default();
        return format!("the model spent the whole {ceiling}-token output ceiling thinking{at} and produced no text, after {spent}");
    }
    format!("the model hit the {ceiling}-token output ceiling and was still truncated after {spent}")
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::anthropic::tests::{Scripted, fake_anthropic, stream_of};
    use crate::secrets::{Binding, Credential, Origin};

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
        let cases: Vec<Json> = serde_json::from_str(include_str!("../../../modules/anthropic/fixtures/json_replies.json")).unwrap();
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

    fn credentials(base_url: &str) -> Credentials {
        vec![Credential {
            name: "anthropic".into(),
            external: "models=@builtin/anthropic".into(),
            binding: Binding::Legacy,
            fields: [("api_key".to_string(), "k".to_string()), ("base_url".to_string(), base_url.to_string())].into_iter().collect(),
            origin: Origin::default(),
        }]
    }

    fn request(budget: Json) -> Json {
        json!({ "system": "s", "blocks": [{ "text": "u" }], "model": "sonnet", "label": "test", "wire": true, "segmentId": "seg", "budget": budget })
    }

    fn cost_of(answer: &Js) -> String {
        answer.get("cost").unwrap().to_json()
    }

    #[tokio::test]
    async fn a_call_answers_the_json_and_the_cost_the_shared_table_prices_its_tokens_at() {
        let (url, _) = fake_anthropic(vec![Scripted::Stream(stream_of(&[("text", "{\"a\":1}")], "end_turn", (1000, 500)))]).await;
        let answer = serve("llm.extractCall.call", &request(json!({ "remainingMicrodollars": null })), &credentials(&url), None).await.ok().unwrap();
        assert_eq!(answer.get("parsedJson").unwrap().to_json(), r#"{"a":1}"#);
        // claude-sonnet-5 is $2 in / $10 out per million: 1000 * 2 + 500 * 10.
        assert_eq!(cost_of(&answer), r#"[{"source":"model:claude-sonnet-5","microdollars":7000}]"#);
    }

    #[tokio::test]
    async fn an_extraction_call_sends_blocks_with_breakpoints_and_answers_its_usage() {
        let (url, seen) = fake_anthropic(vec![Scripted::Stream(stream_of(&[("text", "{}")], "end_turn", (10, 2)))]).await;
        let mut args = request(json!({ "remainingMicrodollars": 1_000_000 }));
        args["blocks"] = json!([{ "text": "a", "cacheBreakpoint": true }, { "text": "b" }]);
        let answer = serve("llm.extractCall.call", &args, &credentials(&url), None).await.ok().unwrap();
        assert_eq!(answer.get("usage").unwrap().get("inputTokens"), Some(&Js::Num(10.into())));
        let sent = &seen.lock().unwrap()[0].0["messages"][0]["content"];
        assert_eq!(*sent, json!([{ "type": "text", "text": "a", "cache_control": { "type": "ephemeral" } }, { "type": "text", "text": "b" }]));
    }

    #[tokio::test]
    async fn a_call_past_its_budget_answers_the_refusal_without_calling() {
        let (url, seen) = fake_anthropic(vec![Scripted::Stream(stream_of(&[("text", "{}")], "end_turn", (1, 1)))]).await;
        let answer = serve("llm.extractCall.call", &request(json!({ "remainingMicrodollars": 0 })), &credentials(&url), None).await.ok().unwrap();
        assert_eq!(answer.get("error").unwrap().get("kind"), Some(&Js::str("budget")));
        assert_eq!(cost_of(&answer), "[]");
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_truncated_extraction_fails_naming_the_ceiling() {
        let (url, _) = fake_anthropic(vec![Scripted::Stream(stream_of(&[("text", "{\"a\":")], "max_tokens", (1, 1)))]).await;
        let mut args = request(json!({ "remainingMicrodollars": null }));
        args["maxTokens"] = json!(50);
        // Every continuation is cut off too, so the call ends truncated.
        let Err(Failed::Run(message)) = serve("llm.extractCall.call", &args, &credentials(&url), None).await else { panic!("expected a run failure") };
        assert_eq!(
            message,
            "Extraction 'test' produced no complete answer: the model hit the 50-token output ceiling and was still truncated after 5 continuations (EXTRACTION_OUTPUT_BUDGET off)."
        );
    }

    #[tokio::test]
    async fn with_the_output_budget_on_the_ceiling_follows_the_input_and_one_continuation_is_allowed() {
        let (url, seen) = fake_anthropic(vec![Scripted::Stream(stream_of(&[("text", "{\"a\":")], "max_tokens", (1, 1)))]).await;
        let Err(Failed::Run(message)) = serve_guarded("llm.extractCall.call", &request(json!({ "remainingMicrodollars": null })), &credentials(&url), Guarded { output_budget: true, run_id: None }).await else {
            panic!("expected a run failure")
        };
        // A two-character input is under the floor.
        assert_eq!(
            message,
            "Extraction 'test' produced no complete answer: the model hit the 8000-token output ceiling and was still truncated after 1 continuation (EXTRACTION_OUTPUT_BUDGET on)."
        );
        let seen = seen.lock().unwrap();
        assert_eq!((seen.len(), &seen[0].0["max_tokens"]), (2, &json!(8000)));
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

    #[tokio::test]
    async fn no_provider_key_fails_naming_the_secrets_entry() {
        let Err(Failed::Run(message)) = serve("llm.extractCall.call", &request(json!({ "remainingMicrodollars": null })), &Vec::new(), None).await else {
            panic!("expected a run failure")
        };
        assert!(message.starts_with("a model call needs a provider key"), "{message}");
    }

    #[tokio::test]
    async fn the_models_door_answers_the_text_the_data_and_the_cost_as_labelled_lines() {
        let (url, _) = fake_anthropic(vec![Scripted::Stream(stream_of(&[("text", "{\"city\":\"Paris\"}")], "end_turn", (1000, 500)))]).await;
        let body = Js::parse(br#"{"label":"affinity.formatLocation","system":"s","userMessage":"u","model":"claude-sonnet-5","schema":{"type":"object"}}"#).unwrap();
        let answer = host_model_call(&body, &credentials(&url)).await.unwrap();
        assert_eq!(answer.get("data").and_then(|d| d.get("city")).and_then(Js::as_str), Some("Paris"));
        assert_eq!(answer.get("cost").unwrap().to_json(), r#"[{"microdollars":7000,"label":"anthropic/claude-sonnet-5"}]"#);
    }

    fn keyed(base_url: &str, api_key: &str) -> Credentials {
        let mut keyed = credentials(base_url);
        keyed[0].fields.insert("api_key".to_string(), api_key.to_string());
        keyed
    }

    fn asked() -> Js {
        Js::parse(br#"{"label":"tg_entity_match","system":"s","userMessage":"u","model":"claude-sonnet-5"}"#).unwrap()
    }

    /// A base address the built in client cannot send to fails with a text that quotes it; the module
    /// that asked is told a fixed text instead.
    #[tokio::test]
    async fn the_asker_is_not_told_the_models_base_address_when_it_cannot_be_reached() {
        let refused = host_model_call(&asked(), &credentials("ftp://models.internal.example:9443/v1")).await.unwrap_err();
        assert_eq!(refused, MODELS_ADDRESS_UNUSABLE);
        assert!(!refused.contains("models.internal") && !refused.contains("9443"), "{refused}");
    }

    /// A vendor's 401 or 403 may quote the key in some form the exact strip misses; the asker is told
    /// the status and nothing from the body.
    #[tokio::test]
    async fn a_refused_key_tells_the_asker_the_status_and_nothing_of_the_vendors_body() {
        const KEY: &str = "sk-ant-test-0123456789abcdefwxyz";
        for status in [401, 403] {
            let masked = format!(r#"{{"type":"error","error":{{"type":"authentication_error","message":"invalid x-api-key {}...{}"}}}}"#, &KEY[..6], &KEY[KEY.len() - 4..]);
            let (url, _) = fake_anthropic(vec![Scripted::Status(status, masked)]).await;
            let refused = host_model_call(&asked(), &keyed(&url, KEY)).await.unwrap_err();
            assert_eq!(refused, format!("the models role's vendor refused its key ({status})"));
            assert!(!refused.contains(&KEY[..6]) && !refused.contains(&KEY[KEY.len() - 4..]), "{refused}");
        }
    }

    /// Any other failure keeps the vendor's words with an exact copy of the key replaced.
    #[tokio::test]
    async fn another_failure_keeps_the_vendors_words_with_the_exact_key_replaced() {
        const KEY: &str = "sk-ant-test-0123456789abcdefwxyz";
        let body = format!(r#"{{"type":"error","error":{{"type":"invalid_request_error","message":"bad request for {KEY}"}}}}"#);
        let (url, _) = fake_anthropic(vec![Scripted::Status(400, body)]).await;
        let refused = host_model_call(&asked(), &keyed(&url, KEY)).await.unwrap_err();
        assert!(refused.contains("bad request for [the models key]"), "{refused}");
        assert!(!refused.contains(KEY), "{refused}");
    }

    /// The line a paid call nobody waits for leaves: its model and cost lines, nothing of the prompt or
    /// the reply.
    #[test]
    fn the_line_for_an_answer_nobody_waits_for_says_the_model_and_the_cost_and_nothing_else() {
        let answered = Ok(r#"{"text":"the reply's own words","data":{"match_index":1},"cost":[{"microdollars":7000,"label":"anthropic/claude-sonnet-5"}],"usage":{"inputTokens":1000,"outputTokens":500}}"#.to_owned());
        assert_eq!(
            unanswered(&Unanswered { model: "claude-sonnet-5", answered: &answered }),
            r#"listen-fire: warning: a model call an installed module asked for ("claude-sonnet-5") ended after the module stopped waiting for it; its cost reached no run: [{"microdollars":7000,"label":"anthropic/claude-sonnet-5"}]"#
        );
        let long = "m".repeat(4 * 1024 * 1024);
        let line = unanswered(&Unanswered { model: &long, answered: &answered });
        assert!(line.starts_with("listen-fire: warning: a model call an installed module asked for (unnamed) ended"), "{}", &line[..line.len().min(200)]);
        assert!(line.len() < 400, "a model listen-fire does not know is not printed: {} bytes", line.len());
        let failed = Err("529 overloaded, with the reply's own words".to_owned());
        let line = unanswered(&Unanswered { model: "claude-sonnet-5", answered: &failed });
        assert!(line.ends_with("its cost reached no run: none reported: the call failed"), "{line}");
        assert!(!line.contains("own words"), "{line}");
    }

    #[tokio::test]
    async fn a_built_in_call_whose_prompt_alone_costs_more_than_is_left_is_refused_before_it_is_made() {
        let (url, seen) = fake_anthropic(vec![Scripted::Stream(stream_of(&[("text", "{}")], "end_turn", (1, 1)))]).await;
        // 4,000 characters is 1,000 tokens in; claude-sonnet-5's $2 per million makes 2,000 microdollars.
        let mut args = request(json!({ "remainingMicrodollars": 1_999 }));
        args["blocks"] = json!([{ "text": "x".repeat(3_999) }]);
        let answer = serve("llm.extractCall.call", &args, &credentials(&url), None).await.ok().unwrap();
        assert_eq!(answer.get("error").unwrap().get("kind"), Some(&Js::str("budget")));
        assert!(seen.lock().unwrap().is_empty());
        args["budget"] = json!({ "remainingMicrodollars": 2_000 });
        let answer = serve("llm.extractCall.call", &args, &credentials(&url), None).await.ok().unwrap();
        assert!(answer.get("error").is_none(), "{}", answer.to_json());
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
    async fn models_module_seeing(
        answer: Js,
        prices: Option<Js>,
    ) -> (crate::remote_slots::ModelsModule, std::sync::Arc<std::sync::atomic::AtomicUsize>, std::sync::Arc<std::sync::Mutex<Vec<Js>>>) {
        use crate::slot_server::{Listen, Refusal};
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let socket = std::env::temp_dir().join(format!("lf-models-{}.sock", uuid::Uuid::new_v4()));
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = calls.clone();
        let methods: &[&str] = if prices.is_some() { &["models.call", "models.prices"] } else { &["models.call"] };
        let manifest = crate::slot_server::manifest("acme_llm", "models", methods);
        tokio::task::spawn_local(crate::slot_server::serve_async(Listen::Unix(socket.clone()), manifest, move |method: String, params: Js, _settings: Js| {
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
        }));
        while !socket.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let process = crate::core::ProcessModule { dir: std::env::temp_dir(), command: Vec::new(), env: Default::default(), url: Some(format!("unix:{}", socket.display())), auth_field: None };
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

    // The built in client continues a cut off reply EXTRACTION_MAX_CONTINUATIONS times
    // with the guard on and MAX_CHAT_CONTINUATIONS with it off, whatever ceiling the
    // caller named (`output_budget` alone picks the count), so a module is sent the same.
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
