//! What a counted call's web request asks before it is sent: a gate the host lends the call, a place from
//! it, and the answer's status handed back when the answer's head arrives.

use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long one request waits for a place, at most. The call's own end cuts it sooner.
pub const MOST_REQUEST_WAIT: Duration = Duration::from_secs(120);

/// How many requests of one call ask its gate at once; the rest wait their turn to ask.
pub const ASKING_PER_CALL: usize = 8;

/// How many requests of one call wait for a place at once, asking or waiting their turn to ask; the one past
/// it is refused at once. Each waiting request holds its headers and body in the host until it is placed.
pub const REQUESTS_WAITING_PER_CALL: usize = 256;

/// What a host holds its counted calls' requests to: how long one request waits for a place, how many
/// requests of one call ask at once, and how many wait at once. The defaults are `MOST_REQUEST_WAIT`,
/// `ASKING_PER_CALL` and `REQUESTS_WAITING_PER_CALL`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestBounds {
    pub most_wait: Duration,
    pub asking_per_call: usize,
    pub waiting_per_call: usize,
}

impl Default for RequestBounds {
    fn default() -> Self {
        RequestBounds { most_wait: MOST_REQUEST_WAIT, asking_per_call: ASKING_PER_CALL, waiting_per_call: REQUESTS_WAITING_PER_CALL }
    }
}

/// What the host lends a call's requests: nothing to ask, or a gate every request asks first.
#[derive(Clone)]
pub enum RequestLimits {
    NotCounted,
    Counted(Arc<dyn RequestGate>),
}

pub trait RequestGate: Send + Sync {
    /// Calls whose gates share a key may share an unnamed request.
    fn key(&self) -> &str;
    /// A place for one request, waited for until `by` at most.
    fn admit(&self, by: Instant) -> Pin<Box<dyn Future<Output = Result<Box<dyn Admitted>, NotAdmitted>> + Send>>;
}

/// A place a gate granted. Dropping it releases the place.
pub trait Admitted: Send {
    /// The answer's head arrived. A 429, or a 503 with a Retry-After, holds the key; the place is released on drop.
    fn answered(self: Box<Self>, status: u16, retry_after: Option<&str>);
}

pub enum NotAdmitted {
    PastCeiling(String),
    LimiterFailed(String),
}

impl NotAdmitted {
    /// What the module's log says of the refusal.
    pub(crate) fn text(&self) -> &str {
        match self {
            NotAdmitted::PastCeiling(text) | NotAdmitted::LimiterFailed(text) => text,
        }
    }
}
