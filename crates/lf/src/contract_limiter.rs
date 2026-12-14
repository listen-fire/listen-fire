//! `listen-fire --contract-limiter`: listen-fire's built-in limiter (`limiter=@builtin/memory`)
//! served as a limiter module, the limiter slot's methods
//! (docs/contracts/limiter-slot.md) as adapter protocol 2 calls over HTTP
//! (crate::slot_server), so the TypeScript contract suite (movement-engine
//! `services/limiter/contract.ts`) holds it to the meaning every limiter has.
//! `--contract-limiter-slot` serves the project's limiter slot instead, a
//! limiter module included.

use std::sync::Arc;

use crate::json::Js;
use crate::limiter::{Limiter, LimiterError};
use crate::limiter::now_ms;
use crate::limiter_module::{acquire_of, grant_wire, hold_until};
use crate::slot_server::{Listen, Refusal};

pub const LIMITER_METHODS: &[&str] = &["limiter.open", "limiter.acquire", "limiter.release", "limiter.throttle"];

pub async fn serve(limiter: Arc<dyn Limiter>, listen: Listen) -> Result<(), String> {
    let manifest = crate::slot_server::manifest(crate::core::MEMORY_LIMITER, "limiter", LIMITER_METHODS);
    // Awaited, so a call that waits on a silent limiter module holds up only the calls behind it.
    crate::slot_server::serve_async(listen, manifest, move |method, params, _settings| {
        let limiter = limiter.clone();
        async move { answer(&*limiter, &method, &params).await }
    })
    .await
}

async fn answer(limiter: &dyn Limiter, method: &str, params: &Js) -> Result<Js, Refusal> {
    let text = |key: &str| params.get(key).and_then(Js::as_str).ok_or_else(|| Refusal::bad_request(format!("{method}: {key}: expected a string")));
    match method {
        // The built-in takes no settings.
        "limiter.open" => Ok(Js::Null),
        "limiter.acquire" => {
            let request = acquire_of(params).map_err(|m| Refusal::bad_request(format!("{method}: {m}")))?;
            limiter.acquire_awaited(&request).await.map(|g| grant_wire(&g, now_ms())).map_err(refusal)
        }
        "limiter.release" => limiter.release_awaited(text("permit")?).await.map(|()| Js::Null).map_err(refusal),
        "limiter.throttle" => {
            let key = text("key")?;
            let until = hold_until(params, now_ms()).map_err(|m| Refusal::bad_request(format!("{method}: {m}")))?;
            limiter.throttle_awaited(key, until).await.map(|()| Js::Null).map_err(refusal)
        }
        other => Err(Refusal::unknown(other)),
    }
}

/// A limiter's failure as the slot says it: a bad request as the limiter said it, any other a
/// fault that may be tried again.
fn refusal(error: LimiterError) -> Refusal {
    match error {
        LimiterError::BadRequest(message) => Refusal::bad_request(message),
        LimiterError::Failed(message) => Refusal::failed(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limiter_module::ModuleLimiter;
    use crate::limiter_module::tests::{client_at, limiter_serving};

    /// LIMITER-ATTACK.md finding 7: a limiter module's own `bad_request` is not a fault worth
    /// asking again, and the bridge passes it on as it came.
    #[test]
    fn a_bad_request_a_limiter_module_answers_reaches_the_caller_as_bad_request() {
        let (url, _) = limiter_serving(|method| match method {
            "limiter.acquire" => Some(Err(("bad_request", "limiter.acquire: not one I keep".into()))),
            "limiter.release" => Some(Err(("module_error", "the database is away".into()))),
            _ => Some(Ok(Js::Null)),
        });
        let limiter = ModuleLimiter::reach(client_at(url, std::time::Duration::from_secs(5)));
        let acquire = Js::parse(br#"{"key":"k","cost":1,"holdMs":1000,"limits":[]}"#).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let refused = runtime.block_on(answer(&limiter, "limiter.acquire", &acquire)).unwrap_err();
        assert_eq!((refused.code.as_str(), refused.message.as_str()), ("bad_request", "limiter.acquire: not one I keep"));
        let failed = runtime.block_on(answer(&limiter, "limiter.release", &Js::parse(br#"{"permit":"p1"}"#).unwrap())).unwrap_err();
        assert_eq!(failed.code, "module_error", "any other failure may be tried again");
    }
}
