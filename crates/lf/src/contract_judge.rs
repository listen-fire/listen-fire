//! `listen-fire --contract-judge-slot`: the project's judge slot served as a judge module, its one
//! method (docs/contracts/judge-slot.md) as adapter protocol 2 calls over HTTP (crate::slot_server),
//! each passed on through listen-fire's own client of the module (crate::remote_slots). An installed
//! judge's model calls go to the project's models role through the door this thread serves, as in a
//! run. The conformance cases (module-runtime `judgeSlotCases`) then hold an installed judge, reached
//! as a run reaches it, to the meaning they hold every judge module to. The settings a request
//! carries are not the module's: it answers under its install's. Each `judge.arbitrate` of an installed
//! judge is a judgment of its own, as in a run (crate::llm_calls::judgment), made for no run and under
//! no budget: its answer's `cost` holds the asked calls' lines, then the judge's own.

use std::sync::Arc;

use crate::json::{Js, Obj};
use crate::slot_client::SlotClient;
use crate::slot_server::{Listen, Refusal};

pub async fn serve(judge: Arc<SlotClient>, name: &str, listen: Listen) -> Result<(), String> {
    let listed = judge.call_async("manifest", Obj::new()).await?;
    let methods: Vec<String> = listed.get("methods").and_then(Js::as_array).into_iter().flatten().filter_map(|m| m.as_str().map(str::to_string)).collect();
    let methods: Vec<&str> = methods.iter().map(String::as_str).filter(|m| *m != "manifest").collect();
    let manifest = crate::slot_server::manifest(name, "judge", &methods);
    crate::slot_server::serve_async(listen, manifest, move |method: String, params: Js, _settings: Js| {
        let judge = judge.clone();
        async move { answer(Answering { judge: &judge, method: &method, params, warn: &|line| eprintln!("{line}") }).await }
    })
    .await
}

/// One call passed on to the judge, and where the line goes for asked calls whose cost no answer carries.
pub(crate) struct Answering<'a> {
    pub judge: &'a SlotClient,
    pub method: &'a str,
    pub params: Js,
    pub warn: &'a dyn Fn(String),
}

pub(crate) async fn answer(answering: Answering<'_>) -> Result<Js, Refusal> {
    let Answering { judge, method, params, warn } = answering;
    #[cfg(not(feature = "wasm"))]
    let _ = warn;
    let Js::Obj(params) = params else { return Err(Refusal::bad_request(format!("{method}: params: expected an object"))) };
    // The module's own refusal goes on with its code: a bad request stays one.
    let refusal = |error: crate::slot_client::SlotError| Refusal { code: error.code, message: error.message, data: error.data };
    #[cfg(feature = "wasm")]
    if method == "judge.arbitrate"
        && let Some(kept) = judge.kept_module()
        && let Some(judgments) = crate::llm_calls::module_judgments()
    {
        let (answered, asked) = crate::llm_calls::judgment(crate::llm_calls::Turn { judgments: &judgments, judge: kept, opening: crate::llm_calls::Opening::default(), judging: judge.call_async_coded(method, params) }).await;
        let as_lines = |lines: &mut dyn Iterator<Item = &(String, i64)>| -> Vec<Js> { lines.map(|(label, micro)| Js::from(crate::obj! { "microdollars" => Js::Num((*micro).into()), "label" => Js::str(label) })).collect() };
        // The caller is charged only through an answer's cost: with no answer, the asked calls' cost is said here or nowhere.
        let lines = || Js::Arr(as_lines(&mut asked.lines.iter())).to_json();
        // The judge answered: the judgment waited for every call it asked for to end first.
        let unclaimed = |what: &str| {
            if !asked.lines.is_empty() {
                warn(format!("listen-fire: warning: {} answered {method} {what} after the model calls it asked for ended; no run takes their cost: {}", judge.label, lines()));
            }
        };
        let answered = match answered {
            Ok(answered) => answered,
            // The host stopped waiting: only the calls that ended by then are counted, and any still running were left to end.
            Err(error) if error.host_gave_up() => {
                if !asked.lines.is_empty() {
                    warn(format!(
                        "listen-fire: warning: listen-fire stopped waiting for {} to answer {method}; no run takes the cost of the model calls it asked for that ended before then: {}. A call it asked for that was still running was left to end, and a warning of its own says its cost when it ends",
                        judge.label,
                        lines()
                    ));
                }
                return Err(refusal(error));
            }
            Err(error) => {
                unclaimed("with an error");
                return Err(refusal(error));
            }
        };
        let Js::Obj(mut answer) = answered else {
            unclaimed("with no object");
            return Err(Refusal { code: "module_error".into(), message: format!("{}: {method} answered no object", judge.label), data: None });
        };
        let own = crate::remote_slots::checked_cost_lines(answer.get("cost")).map_err(|why| {
            unclaimed("with a malformed cost");
            Refusal { code: "module_error".into(), message: format!("{}: {method} answered {why}", judge.label), data: None }
        })?;
        let lines = as_lines(&mut asked.lines.iter().chain(&own));
        answer.insert("cost".into(), Js::Arr(lines));
        return Ok(Js::Obj(answer));
    }
    judge.call_async_coded(method, params).await.map_err(refusal)
}
