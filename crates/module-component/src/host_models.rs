//! Every ask a door hands on carries the door's identity and a number in the order it was sent through
//! that door, and the door counts them, so the host can tell which copy of a module asked, and which of
//! its asks were sent before a point in time the host chose (a judge's answer), even when they reach it
//! after. A host lends each copy of a module a door of its own (`another`). A door the host closed
//! refuses every ask with the host's text, before the ask reaches the host.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::{Semaphore, mpsc, oneshot};
use wasmtime::component::{Accessor, Linker};

use super::Guest;

pub const HOST_MODELS: &str = "lf:module/host-models@0.1.0";
pub const MODEL_REQUEST_BYTES: usize = 4 * 1024 * 1024;
pub const MODEL_CALLS_PER_INSTANCE: usize = 4;

/// Why a module that asks the models role without declaring the capability is lent nothing. The host decides who is lent a door by what it passes in `Loading::models`.
pub const MODELS_ONLY_TO_A_DECLARING_MODULE: &str = "listen-fire lends the models role only to a module that declares the capability models";

const DOOR_CLOSED: &str = "listen-fire stopped answering model calls before this one was answered";

/// What a module's instances are lent of the models role.
#[derive(Debug, Clone)]
pub enum AskingModels {
    /// Nothing: every call answers this text.
    Refused(String),
    To(ModelsDoor),
}

/// Where a module's model calls go: the host's side of a channel, served where the host answers model
/// calls. Its clones are the same door.
#[derive(Debug, Clone)]
pub struct ModelsDoor {
    asks: mpsc::UnboundedSender<ModelAsk>,
    /// Numbered, sent and closed under one lock, so the numbers are the order of sending, they count
    /// only the asks sent, and no ask passes the door once it is closed.
    own: Arc<Mutex<Own>>,
    id: u64,
}

#[derive(Debug, Default)]
struct Own {
    sent: u64,
    closed: Option<String>,
}

/// One model call handed to the host: the request as the module wrote it, where its answer goes, the
/// door it came through (`ModelsDoor::id`), and its number on that door (the first ask is 1). A host
/// that finds `answer` closed knows the module no longer waits.
#[derive(Debug)]
pub struct ModelAsk {
    pub request: String,
    pub answer: oneshot::Sender<Result<String, String>>,
    pub door: u64,
    pub number: u64,
}

/// The host's side of a door and of every door `another` made from it: the asks.
pub struct ModelAsks {
    asked: mpsc::UnboundedReceiver<ModelAsk>,
}

impl ModelAsks {
    pub async fn recv(&mut self) -> Option<ModelAsk> {
        self.asked.recv().await
    }
}

impl ModelsDoor {
    /// A door, and the asks it hands on, for the host to serve.
    pub fn open() -> (ModelsDoor, ModelAsks) {
        let (asks, asked) = mpsc::unbounded_channel();
        (ModelsDoor::to(asks), ModelAsks { asked })
    }

    fn to(asks: mpsc::UnboundedSender<ModelAsk>) -> ModelsDoor {
        static DOORS: AtomicU64 = AtomicU64::new(0);
        ModelsDoor { asks, own: Arc::default(), id: DOORS.fetch_add(1, Ordering::Relaxed) + 1 }
    }

    /// Another door to the same host, open, with an identity and a count of its own.
    pub fn another(&self) -> ModelsDoor {
        ModelsDoor::to(self.asks.clone())
    }

    /// What tells this door's asks from another door's (`ModelAsk::door`).
    pub fn id(&self) -> u64 {
        self.id
    }

    /// How many asks this door has handed on so far.
    pub fn sent(&self) -> u64 {
        self.own().sent
    }

    /// From now on every ask through this door is answered `why`, and none reaches the host.
    pub fn close(&self, why: String) {
        self.own().closed = Some(why);
    }

    fn own(&self) -> std::sync::MutexGuard<'_, Own> {
        self.own.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn send(&self, request: String, answer: oneshot::Sender<Result<String, String>>) -> Result<(), String> {
        let mut own = self.own();
        if let Some(why) = &own.closed {
            return Err(why.clone());
        }
        let number = own.sent + 1;
        self.asks.send(ModelAsk { request, answer, door: self.id, number }).map_err(|_| DOOR_CLOSED.to_owned())?;
        own.sent = number;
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
    door.send(request, answer)?;
    answered.await.unwrap_or_else(|_| Err(DOOR_CLOSED.to_owned()))
}

/// Links `host-models`; a component that does not import it is unaffected.
pub(crate) fn link(linker: &mut Linker<Guest>) -> wasmtime::Result<()> {
    linker.instance(HOST_MODELS)?.func_wrap_concurrent("call", |accessor: &Accessor<Guest>, (request,): (String,)| {
        let asking = accessor.with(|mut access| access.get().models.clone());
        Box::pin(async move { wasmtime::Result::Ok((ask(asking, request).await,)) })
    })
}
