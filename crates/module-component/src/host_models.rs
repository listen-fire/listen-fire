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
//!
//! Every ask a door hands on is numbered in the order it was sent, and the door counts them, so the
//! host can tell which asks were sent before a point in time it chose (a judge's answer) even when
//! they reach it after.

use std::sync::{Arc, Mutex};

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
    /// The channel, and how many asks were sent on it: numbered and sent under one lock, so the
    /// numbers are the order of sending and count only the asks sent.
    asks: Arc<Mutex<(mpsc::UnboundedSender<ModelAsk>, u64)>>,
}

/// One model call handed to the host: the request as the module wrote it, where its answer goes, and
/// its number (the first ask sent through the door is 1). A host that finds `answer` closed knows the
/// module no longer waits.
#[derive(Debug)]
pub struct ModelAsk {
    pub request: String,
    pub answer: oneshot::Sender<Result<String, String>>,
    pub number: u64,
}

/// The host's side of a door: the asks, and how many were sent.
pub struct ModelAsks {
    asked: mpsc::UnboundedReceiver<ModelAsk>,
    sent: SentAsks,
}

/// How many asks a door has handed on so far, read wherever the host needs it.
#[derive(Debug, Clone)]
pub struct SentAsks(Arc<Mutex<(mpsc::UnboundedSender<ModelAsk>, u64)>>);

impl SentAsks {
    pub fn count(&self) -> u64 {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).1
    }
}

impl ModelAsks {
    pub async fn recv(&mut self) -> Option<ModelAsk> {
        self.asked.recv().await
    }

    pub fn sent(&self) -> SentAsks {
        self.sent.clone()
    }
}

impl ModelsDoor {
    /// A door, and the asks it hands on, for the host to serve.
    pub fn open() -> (ModelsDoor, ModelAsks) {
        let (asks, asked) = mpsc::unbounded_channel();
        let asks = Arc::new(Mutex::new((asks, 0)));
        (ModelsDoor { asks: asks.clone() }, ModelAsks { asked, sent: SentAsks(asks) })
    }

    fn send(&self, request: String, answer: oneshot::Sender<Result<String, String>>) -> Result<(), ()> {
        let mut sending = self.asks.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let number = sending.1 + 1;
        sending.0.send(ModelAsk { request, answer, number }).map_err(drop)?;
        sending.1 = number;
        Ok(())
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
    door.send(request, answer).map_err(|()| DOOR_CLOSED.to_owned())?;
    answered.await.unwrap_or_else(|_| Err(DOOR_CLOSED.to_owned()))
}

/// Links `host-models`; a component that does not import it is unaffected.
pub(crate) fn link(linker: &mut Linker<Guest>) -> wasmtime::Result<()> {
    linker.instance(HOST_MODELS)?.func_wrap_concurrent("call", |accessor: &Accessor<Guest>, (request,): (String,)| {
        let asking = accessor.with(|mut access| access.get().models.clone());
        Box::pin(async move { wasmtime::Result::Ok((ask(asking, request).await,)) })
    })
}
