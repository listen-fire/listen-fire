//! `listen-fire --contract-models-slot`: the project's models slot served as a models module, its
//! methods (docs/contracts/models-slot.md) as adapter protocol 2 calls over HTTP
//! (crate::slot_server), each passed on through listen-fire's own client of the module
//! (crate::remote_slots) and counted under the limits it declares. The conformance cases
//! (module-runtime `modelsSlotCases`) then hold an installed models module, reached as a run reaches
//! it, to the meaning they hold every models module to. The settings a request carries are not the
//! module's: it answers under its install's.

use std::sync::Arc;

use crate::json::{Js, Obj};
use crate::remote_slots::ModelsModule;
use crate::slot_server::{Listen, Refusal};

pub async fn serve(models: Arc<ModelsModule>, name: &str, listen: Listen) -> Result<(), String> {
    let listed = models.client.call_async("manifest", Obj::new()).await?;
    let methods: Vec<String> = listed.get("methods").and_then(Js::as_array).into_iter().flatten().filter_map(|m| m.as_str().map(str::to_string)).collect();
    let methods: Vec<&str> = methods.iter().map(String::as_str).filter(|m| *m != "manifest").collect();
    let manifest = crate::slot_server::manifest(name, "models", &methods);
    crate::slot_server::serve_async(listen, manifest, move |method: String, params: Js, _settings: Js| {
        let models = models.clone();
        async move { answer(&models, &method, params).await }
    })
    .await
}

async fn answer(models: &ModelsModule, method: &str, params: Js) -> Result<Js, Refusal> {
    let Js::Obj(params) = params else { return Err(Refusal::bad_request(format!("{method}: params: expected an object"))) };
    let asking = models.client.call_async_coded(method, params);
    let answered = match method {
        "models.call" => models.counted(asking).await.map_err(Refusal::failed)?,
        _ => asking.await,
    };
    // The module's own refusal goes on with its code: a bad request stays one.
    answered.map_err(|error| Refusal { code: error.code, message: error.message, data: error.data })
}
