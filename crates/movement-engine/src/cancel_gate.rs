//! When a run asks its host whether it was cancelled (`control.cancel`).
//! Each ask is a round trip out of the engine, so a host that can cancel is
//! asked at a bounded cost rather than before every statement:
//!
//! - before the first statement of every segment, so a run cancelled while
//!   it waited stops as it wakes;
//! - before every other request that leaves the run (a read, a write, a
//!   link, a wait, a fire, a plugin or module call), so nothing outside the
//!   run changes after the ask that follows a cancel;
//! - at least once every `cancelCheckEvery` statements since the last ask,
//!   so a long stretch of pure computation still stops.
//!
//! Once an ask answers yes the run is cancelled for the rest of the segment:
//! no later request leaves, whatever the failure it meets is caught by, and
//! the run ends cancelled.

use std::cell::Cell;

use crate::host::{Family, Request};

/// How many statements may run between two asks when the host names no
/// other number.
pub const DEFAULT_CHECK_EVERY: u32 = 256;

pub(crate) struct CancelGate {
    every: u32,
    since_ask: Cell<u32>,
    /// The last word from the host was an ask answered no: a request sent
    /// now is sent at the same moment as that answer, so it needs no ask of
    /// its own.
    clear: Cell<bool>,
    found: Cell<bool>,
}

impl CancelGate {
    /// A segment's gate: its first statement is due an ask.
    pub(crate) fn new(every: u32) -> CancelGate {
        CancelGate { every, since_ask: Cell::new(every), clear: Cell::new(false), found: Cell::new(false) }
    }

    /// Whether the statement about to run is due an ask. One that is not
    /// runs after the host's last word, so its requests are asked for.
    pub(crate) fn statement_due(&self) -> bool {
        let due = self.found.get() || self.since_ask.get() >= self.every;
        if !due {
            self.clear.set(false);
        }
        due
    }

    /// The statement past its boundary runs: one more since the last ask.
    pub(crate) fn statement_runs(&self) {
        self.since_ask.set(self.since_ask.get().saturating_add(1));
    }

    /// Whether a request about to leave the run needs an ask first.
    pub(crate) fn request_due(&self) -> bool {
        self.found.get() || !self.clear.get()
    }

    pub(crate) fn found(&self) -> bool {
        self.found.get()
    }

    /// An ask's answer.
    pub(crate) fn answered(&self, cancelled: bool) {
        self.since_ask.set(0);
        self.clear.set(!cancelled);
        if cancelled {
            self.found.set(true);
        }
    }

    /// Another request, of any family, was sent or answered: the host may
    /// have changed its answer since the last ask.
    pub(crate) fn exchanged(&self) {
        self.clear.set(false);
    }
}

/// Whether `request` is one the gate stands before. The gate's own ask, the
/// run's trace, its log lines and the release of a lock it holds are not:
/// they change nothing outside the run, and a cancelled run still hands
/// over its record and lets go of what it holds.
pub(crate) fn leaves_the_run(request: &Request) -> bool {
    match request.family {
        Family::ControlCancel | Family::Trace | Family::Log => false,
        Family::Locks => request.method != "release",
        Family::Adapters
        | Family::Llm
        | Family::LlmExtractCall
        | Family::LlmTransforms
        | Family::ParkSink
        | Family::Park
        | Family::ParkWaits
        | Family::ParkSources
        | Family::Clock
        | Family::Files
        | Family::Ids
        | Family::Runs
        | Family::Check => true,
        #[cfg(test)]
        Family::Echo => true,
    }
}
