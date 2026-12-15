//! `listen-fire --contract-judge-slot`: the project's judge slot served as a judge module, its one
//! method (docs/contracts/judge-slot.md) as adapter protocol 2 calls over HTTP (crate::slot_server),
//! each passed on through listen-fire's own client of the module (crate::remote_slots). An installed
//! judge's model calls go to the project's models role through the door this thread serves, as in a
//! run. The conformance cases (module-runtime `judgeSlotCases`) then hold an installed judge, reached
//! as a run reaches it, to the meaning they hold every judge module to. The settings a request
//! carries are not the module's: it answers under its install's.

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
        async move { answer(&judge, &method, params).await }
    })
    .await
}

async fn answer(judge: &SlotClient, method: &str, params: Js) -> Result<Js, Refusal> {
    let Js::Obj(params) = params else { return Err(Refusal::bad_request(format!("{method}: params: expected an object"))) };
    // The module's own refusal goes on with its code: a bad request stays one.
    judge.call_async_coded(method, params).await.map_err(|error| Refusal { code: error.code, message: error.message, data: error.data })
}
