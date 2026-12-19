//! A run's count of the requests it made to outside systems, against lf.yaml's `maxRunRequests`. A module
//! served by Node states its own number on each answer (`requests`), and an answer that states none counts one;
//! a WebAssembly module's requests are counted by the host as it sends each one; the host's own read of a file
//! link a module answered counts once per try. The count carries across a wait through the store: a segment
//! starts from the run's total and adds its own at its end.

use std::sync::atomic::{AtomicU64, Ordering};

/// The name a run that reached its limit fails with.
pub const RUN_REQUEST_LIMIT_NAME: &str = "RunRequestLimitExceeded";

/// The ceiling on calls to modules this replaced. A host that still sets it is refused, never ignored: the operator
/// meant to bound the run, and the number would not mean what it meant.
pub const RETIRED_CEILING_ENV: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// One run's requests, as one segment of it counts them.
#[derive(Debug)]
pub struct RunRequests {
    run_id: String,
    limit: u64,
    /// What the run's segments before this one made.
    before: u64,
    /// What this segment made.
    here: AtomicU64,
    /// Requests the limit refused while this segment ran: a call that had one refused failed by the limit,
    /// whatever its module answered after.
    refused: AtomicU64,
}

/// What a segment's count opens from.
pub struct Opening<'a> {
    pub run_id: &'a str,
    /// lf.yaml's `maxRunRequests`.
    pub limit: u64,
    /// What the run made before this segment, as the store keeps it.
    pub before: u64,
    /// The host's environment, asked for the retired variable.
    pub env: &'a dyn Fn(&str) -> Option<String>,
}

impl RunRequests {
    pub fn open(opening: Opening<'_>) -> Result<RunRequests, String> {
        let Opening { run_id, limit, before, env } = opening;
        if env(RETIRED_CEILING_ENV).is_some() {
            return Err(format!(
                "{RETIRED_CEILING_ENV} is retired in listen-fire 0.18: a run's limit now counts requests to outside systems. Set maxRunRequests in lf.yaml (default {}) and unset the variable.",
                crate::project::DEFAULT_RUN_REQUESTS
            ));
        }
        Ok(RunRequests { run_id: run_id.to_owned(), limit, before, here: AtomicU64::new(0), refused: AtomicU64::new(0) })
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// What the run has made, this segment included.
    pub fn made(&self) -> u64 {
        self.before.saturating_add(self.here.load(Ordering::SeqCst))
    }

    /// What this segment made, for the store to add to the run's total.
    pub fn made_here(&self) -> u64 {
        self.here.load(Ordering::SeqCst)
    }

    /// Whether a call to `next` (a module's name) may start: the run has room for at least one more request.
    pub fn room_for(&self, next: &str) -> Result<(), String> {
        match self.made() < self.limit {
            true => Ok(()),
            false => Err(self.reached(next)),
        }
    }

    /// Requests a call made, counted after they were sent: a call that crosses the limit is not undone.
    pub fn add(&self, requests: u64) {
        let _ = self.here.try_update(Ordering::SeqCst, Ordering::SeqCst, |here| Some(here.saturating_add(requests)));
    }

    /// One request about to be sent for `next`, counted only when the run has room for it.
    pub fn take_one(&self, next: &str) -> Result<(), String> {
        let before = self.before;
        let limit = self.limit;
        let taken = self.here.try_update(Ordering::SeqCst, Ordering::SeqCst, |here| (before.saturating_add(here) < limit).then(|| here.saturating_add(1)));
        taken.map(drop).map_err(|_| {
            self.refused.fetch_add(1, Ordering::SeqCst);
            self.reached(next)
        })
    }

    /// How many requests the limit refused so far in this segment.
    pub fn refusals(&self) -> u64 {
        self.refused.load(Ordering::SeqCst)
    }

    /// The run's failure, naming the module the refused request was for (its package name where it has one).
    pub fn reached(&self, next: &str) -> String {
        format!(
            "Run request limit reached: this run made {} requests to outside systems, the most one run may make (lf.yaml's maxRunRequests). The next was to \"{next}\". If the run needs more, raise maxRunRequests in lf.yaml; otherwise narrow the walk with a WHERE or a LIMIT.",
            self.made()
        )
    }
}

#[cfg(test)]
impl RunRequests {
    /// A run whose limit no test reaches, for tests of what a call inside a run is lent.
    pub fn for_test() -> &'static std::sync::Arc<RunRequests> {
        static UNREACHED: std::sync::LazyLock<std::sync::Arc<RunRequests>> =
            std::sync::LazyLock::new(|| std::sync::Arc::new(RunRequests::open(Opening { run_id: "test", limit: u64::MAX, before: 0, env: &|_| None }).unwrap()));
        &UNREACHED
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(limit: u64, before: u64) -> RunRequests {
        RunRequests::open(Opening { run_id: "r", limit, before, env: &|_| None }).unwrap()
    }

    #[test]
    fn a_call_that_crosses_the_limit_completes_and_the_next_is_refused() {
        let run = opened(5, 0);
        run.room_for("m").unwrap();
        run.add(4);
        run.room_for("m").unwrap();
        run.add(2);
        assert_eq!(run.made(), 6);
        let refused = run.room_for("@lf/pipedrive").unwrap_err();
        assert!(refused.starts_with("Run request limit reached: this run made 6 requests to outside systems"), "{refused}");
        assert!(refused.contains("The next was to \"@lf/pipedrive\"."), "{refused}");
    }

    #[test]
    fn a_request_the_host_sends_is_counted_only_within_the_limit() {
        let run = opened(3, 1);
        run.take_one("m").unwrap();
        run.take_one("m").unwrap();
        assert!(run.take_one("m").is_err());
        assert_eq!((run.made(), run.made_here(), run.refusals()), (3, 2, 1));
    }

    #[test]
    fn the_count_starts_from_what_the_run_made_before() {
        let run = opened(5, 5);
        assert!(run.room_for("m").is_err());
        assert_eq!(run.made_here(), 0);
    }

    #[test]
    fn a_set_retired_ceiling_refuses_the_run_whatever_it_is_set_to() {
        for value in ["2000", "0", ""] {
            let refused = RunRequests::open(Opening { run_id: "r", limit: 10, before: 0, env: &|name| (name == RETIRED_CEILING_ENV).then(|| value.to_owned()) }).unwrap_err();
            assert_eq!(
                refused,
                "REMOTE_ADAPTER_MAX_CALLS_PER_RUN is retired in listen-fire 0.18: a run's limit now counts requests to outside systems. Set maxRunRequests in lf.yaml (default 10000) and unset the variable."
            );
        }
    }
}
