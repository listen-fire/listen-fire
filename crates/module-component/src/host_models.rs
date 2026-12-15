//! The lent call to the models role: `lf:module/host-models`, one model request handed to the host.
//! The module's instance never makes the call: it hands the request over a channel to the thread the
//! host chose (`ModelsDoor`), which answers it, and the instance waits for the answer as it waits for
//! any host call. What a module is lent is decided by its loader (`AskingModels`); an adapter is lent
//! nothing.
//!
//! Each instance has at most `MODEL_CALLS_PER_INSTANCE` calls in flight and sends no request over
//! `MODEL_REQUEST_BYTES`. A call whose instance ends (a trap, a spin, its module dropped) drops its
//! wait for the answer, which frees its place in the instance's count and tells the host's side that
//! no one is waiting.

use std::sync::Arc;

use tokio::sync::{Semaphore, mpsc, oneshot};
use wasmtime::component::{Accessor, Linker};

use super::Guest;

pub const HOST_MODELS: &str = "lf:module/host-models@0.1.0";
pub const MODEL_REQUEST_BYTES: usize = 4 * 1024 * 1024;
pub const MODEL_CALLS_PER_INSTANCE: usize = 4;

/// Why a module that does not fill a role asking the models role is lent nothing.
pub const MODELS_ONLY_TO_A_ROLE: &str = "listen-fire lends the models role only to a module that fills a role";

const DOOR_CLOSED: &str = "listen-fire stopped answering model calls before this one was answered";

/// What a module's instances are lent of the models role.
#[derive(Debug, Clone)]
pub enum AskingModels {
    /// Nothing: every call answers this text.
    Refused(String),
    To(ModelsDoor),
}

/// Where a module's model calls go: the host's side of a channel, served where the host answers model
/// calls.
#[derive(Debug, Clone)]
pub struct ModelsDoor {
    asks: mpsc::UnboundedSender<ModelAsk>,
}

/// One model call handed to the host: the request as the module wrote it, and where its answer goes.
/// A host that finds `answer` closed knows the module no longer waits.
#[derive(Debug)]
pub struct ModelAsk {
    pub request: String,
    pub answer: oneshot::Sender<Result<String, String>>,
}

impl ModelsDoor {
    /// A door, and the asks it hands on, for the host to serve.
    pub fn open() -> (ModelsDoor, mpsc::UnboundedReceiver<ModelAsk>) {
        let (asks, asked) = mpsc::unbounded_channel();
        (ModelsDoor { asks }, asked)
    }
}

/// One instance's share of the lend: what its module is lent, and its calls in flight.
#[derive(Clone)]
pub(crate) struct Asking {
    lent: Arc<AskingModels>,
    in_flight: Arc<Semaphore>,
}

impl Asking {
    pub(crate) fn new(lent: Arc<AskingModels>) -> Asking {
        Asking { lent, in_flight: Arc::new(Semaphore::new(MODEL_CALLS_PER_INSTANCE)) }
    }
}

async fn ask(asking: Asking, request: String) -> Result<String, String> {
    let door = match &*asking.lent {
        AskingModels::Refused(why) => return Err(why.clone()),
        AskingModels::To(door) => door,
    };
    if request.len() > MODEL_REQUEST_BYTES {
        return Err(format!("a model request is at most {MODEL_REQUEST_BYTES} bytes; this one is {}", request.len()));
    }
    let _place = asking
        .in_flight
        .try_acquire_owned()
        .map_err(|_| format!("this module has {MODEL_CALLS_PER_INSTANCE} model calls in flight already, the most one module may at once"))?;
    let (answer, answered) = oneshot::channel();
    door.asks.send(ModelAsk { request, answer }).map_err(|_| DOOR_CLOSED.to_owned())?;
    answered.await.unwrap_or_else(|_| Err(DOOR_CLOSED.to_owned()))
}

/// Links `host-models`; a component that does not import it is unaffected.
pub(crate) fn link(linker: &mut Linker<Guest>) -> wasmtime::Result<()> {
    linker.instance(HOST_MODELS)?.func_wrap_concurrent("call", |accessor: &Accessor<Guest>, (request,): (String,)| {
        let asking = accessor.with(|mut access| access.get().models.clone());
        Box::pin(async move { wasmtime::Result::Ok((ask(asking, request).await,)) })
    })
}
