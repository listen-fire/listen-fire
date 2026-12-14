//! The limiter's decision, apart from the database that holds its state: given the calls in each
//! rate limit's window and the instant, is a call granted, and if not, when to ask again. Ported
//! from the Node limiter's `windowing.ts`, and with it the engine's `inWindow`, `windowCost` and
//! `windowRetryAt`, so this module means what every other limiter means by `calls`/`perMs`.
//! Numbers are `f64` because they are JavaScript numbers on the wire and in the Node limiter.

use std::collections::HashMap;

/// How soon a call refused for concurrency asks again if nothing frees a place sooner (a release
/// carries no wake-up across hosts).
pub const CONCURRENCY_RECHECK_MS: f64 = 1_000.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Limit {
    pub key: String,
    pub calls: Option<f64>,
    pub per_ms: Option<f64>,
    pub concurrent: Option<f64>,
}

impl Limit {
    /// `calls` per `per_ms`, when the limit gives both.
    pub fn rate(&self) -> Option<(f64, f64)> {
        Some((self.calls?, self.per_ms?))
    }
}

/// `limiter.acquire`'s params.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitRequest {
    pub key: String,
    pub cost: f64,
    pub limits: Vec<Limit>,
    pub hold_ms: f64,
}

/// One call counted in a rate limit's window: when it was granted, and for how much.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowCall {
    pub at: f64,
    pub cost: f64,
}

/// The permits live in a bucket: how many, and when the first lapses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeldState {
    pub count: f64,
    pub soonest_lapse: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Counted {
    pub bucket: String,
    pub call: WindowCall,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Refused { retry_at: f64 },
    Granted {
        /// The calls to store, one per rate limit the call counts in.
        counted: Vec<Counted>,
        /// The buckets the permit holds a place in.
        holds: Vec<String>,
    },
}

pub struct Deciding<'a> {
    pub request: &'a LimitRequest,
    /// Each rate limit's calls, oldest first.
    pub windows: &'a HashMap<String, Vec<WindowCall>>,
    pub held: &'a HashMap<String, HeldState>,
    pub now: f64,
}

/// What one call counts for in a window of `calls`: a call costing more than the whole window
/// takes all of it, so it waits for an empty one.
fn window_cost(cost: f64, calls: f64) -> f64 {
    cost.min(calls)
}

/// The calls still in the window at `now`: a call granted at `at` leaves it at `at + per_ms`.
fn in_window(calls: &[WindowCall], per_ms: f64, now: f64) -> Vec<WindowCall> {
    calls.iter().copied().filter(|call| call.at + per_ms > now).collect()
}

/// When a call costing `cost` fits a window of `calls` per `per_ms` already holding `window`
/// (oldest first): None if it fits now, else the instant enough of the oldest calls have left.
fn window_retry_at(window: &[WindowCall], (calls, per_ms): (f64, f64), cost: f64) -> Option<f64> {
    let mut held: f64 = window.iter().map(|call| call.cost).sum();
    let needed = window_cost(cost, calls);
    if held + needed <= calls {
        return None;
    }
    for call in window {
        held -= call.cost;
        if held + needed <= calls {
            return Some(call.at + per_ms);
        }
    }
    // Unreachable while every call in the window costs at most `calls`.
    None
}

pub fn decide(deciding: Deciding<'_>) -> Decision {
    let Deciding { request, windows, held, now } = deciding;
    let mut retry_at: Option<f64> = None;
    let mut later = |at: f64| retry_at = Some(retry_at.map_or(at, |was| was.max(at)));

    for limit in &request.limits {
        if let Some((calls, per_ms)) = limit.rate() {
            let window = in_window(windows.get(&limit.key).map_or(&[][..], Vec::as_slice), per_ms, now);
            if let Some(room) = window_retry_at(&window, (calls, per_ms), request.cost) {
                later(room);
            }
        }
        if let (Some(concurrent), Some(held)) = (limit.concurrent, held.get(&limit.key))
            && held.count >= concurrent
        {
            later(held.soonest_lapse.min(now + CONCURRENCY_RECHECK_MS));
        }
    }
    if let Some(retry_at) = retry_at {
        return Decision::Refused { retry_at };
    }

    let mut counted = Vec::new();
    let mut holds = Vec::new();
    for limit in &request.limits {
        if let Some((calls, _)) = limit.rate() {
            counted.push(Counted { bucket: limit.key.clone(), call: WindowCall { at: now, cost: window_cost(request.cost, calls) } });
        }
        if limit.concurrent.is_some() {
            holds.push(limit.key.clone());
        }
    }
    Decision::Granted { counted, holds }
}

/// Ported one for one from the Node limiter's `__test__/windowing.unit.test.ts`, with its numbers.
#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_000_000.0;

    fn limit(key: &str) -> Limit {
        Limit { key: key.into(), calls: None, per_ms: None, concurrent: None }
    }

    fn rate(key: &str, calls: f64, per_ms: f64) -> Limit {
        Limit { calls: Some(calls), per_ms: Some(per_ms), ..limit(key) }
    }

    fn concurrent(key: &str, concurrent: f64) -> Limit {
        Limit { concurrent: Some(concurrent), ..limit(key) }
    }

    #[derive(Default)]
    struct Options {
        windows: Vec<(&'static str, Vec<WindowCall>)>,
        held: Vec<(&'static str, HeldState)>,
        cost: Option<f64>,
    }

    fn run(limits: Vec<Limit>, options: Options) -> Decision {
        let request = LimitRequest { key: "caller".into(), cost: options.cost.unwrap_or(1.0), limits, hold_ms: 60_000.0 };
        let windows = options.windows.into_iter().map(|(key, calls)| (key.to_string(), calls)).collect();
        let held = options.held.into_iter().map(|(key, state)| (key.to_string(), state)).collect();
        decide(Deciding { request: &request, windows: &windows, held: &held, now: NOW })
    }

    fn calls(ats: &[f64]) -> Vec<WindowCall> {
        ats.iter().map(|&at| WindowCall { at, cost: 1.0 }).collect()
    }

    fn granted(counted: &[(&str, f64, f64)], holds: &[&str]) -> Decision {
        Decision::Granted {
            counted: counted.iter().map(|&(bucket, at, cost)| Counted { bucket: bucket.into(), call: WindowCall { at, cost } }).collect(),
            holds: holds.iter().map(|hold| hold.to_string()).collect(),
        }
    }

    fn held(count: f64, soonest_lapse: f64) -> HeldState {
        HeldState { count, soonest_lapse }
    }

    // rate windows

    #[test]
    fn rate_windows_an_empty_window_grants_and_counts_the_call_now() {
        assert_eq!(run(vec![rate("r", 4.0, 1_000.0)], Options::default()), granted(&[("r", NOW, 1.0)], &[]));
    }

    #[test]
    fn rate_windows_a_full_window_refuses_until_its_oldest_call_leaves() {
        let windows = vec![("r", calls(&[NOW - 900.0, NOW - 100.0, NOW - 50.0, NOW]))];
        assert_eq!(run(vec![rate("r", 4.0, 1_000.0)], Options { windows, ..Options::default() }), Decision::Refused { retry_at: NOW + 100.0 });
    }

    #[test]
    fn rate_windows_a_call_that_has_left_the_window_counts_for_nothing() {
        let windows = vec![("r", calls(&[NOW - 1_000.0, NOW - 100.0, NOW - 50.0, NOW]))];
        assert!(matches!(run(vec![rate("r", 4.0, 1_000.0)], Options { windows, ..Options::default() }), Decision::Granted { .. }));
    }

    #[test]
    fn rate_windows_a_cost_waits_until_enough_of_the_oldest_calls_have_left() {
        let windows = vec![("r", calls(&[NOW - 900.0, NOW - 600.0, NOW - 300.0]))];
        assert_eq!(run(vec![rate("r", 4.0, 1_000.0)], Options { windows, cost: Some(3.0), ..Options::default() }), Decision::Refused { retry_at: NOW + 400.0 });
    }

    #[test]
    fn rate_windows_a_cost_above_the_whole_window_waits_for_an_empty_one_then_takes_it_all() {
        let windows = vec![("r", calls(&[NOW - 900.0, NOW - 200.0]))];
        assert_eq!(run(vec![rate("r", 4.0, 1_000.0)], Options { cost: Some(10.0), windows, ..Options::default() }), Decision::Refused { retry_at: NOW + 800.0 });
        let empty = run(vec![rate("r", 4.0, 1_000.0)], Options { cost: Some(10.0), ..Options::default() });
        assert!(matches!(&empty, Decision::Granted { counted, .. } if counted == &[Counted { bucket: "r".into(), call: WindowCall { at: NOW, cost: 4.0 } }]), "{empty:?}");
    }

    // concurrency

    #[test]
    fn concurrency_room_under_the_limit_grants_and_holds_a_place_in_the_bucket() {
        let decision = run(vec![concurrent("c", 2.0)], Options { held: vec![("c", held(1.0, NOW + 5.0))], ..Options::default() });
        assert!(matches!(&decision, Decision::Granted { holds, .. } if holds == &["c"]), "{decision:?}");
    }

    #[test]
    fn concurrency_a_full_bucket_refuses_until_the_first_permit_lapses() {
        let decision = run(vec![concurrent("c", 2.0)], Options { held: vec![("c", held(2.0, NOW + 300.0))], ..Options::default() });
        assert_eq!(decision, Decision::Refused { retry_at: NOW + 300.0 });
    }

    #[test]
    fn concurrency_a_lapse_further_off_than_the_recheck_interval_is_not_waited_for() {
        let decision = run(vec![concurrent("c", 2.0)], Options { held: vec![("c", held(2.0, NOW + 60_000.0))], ..Options::default() });
        assert_eq!(decision, Decision::Refused { retry_at: NOW + 1_000.0 });
    }

    // several limits at once

    #[test]
    fn several_limits_a_refusal_counts_the_call_in_none_of_them() {
        let decision = run(vec![rate("r", 5.0, 1_000.0), concurrent("c", 1.0)], Options { held: vec![("c", held(1.0, NOW + 100.0))], ..Options::default() });
        assert!(matches!(decision, Decision::Refused { .. }), "{decision:?}");
    }

    #[test]
    fn several_limits_the_latest_retry_among_the_refusals_stands() {
        let decision = run(
            vec![rate("r", 1.0, 1_000.0), concurrent("c", 1.0)],
            Options { windows: vec![("r", calls(&[NOW]))], held: vec![("c", held(1.0, NOW + 100.0))], ..Options::default() },
        );
        assert_eq!(decision, Decision::Refused { retry_at: NOW + 1_000.0 });
    }

    #[test]
    fn several_limits_a_grant_counts_in_every_limit() {
        let decision = run(vec![rate("r", 5.0, 1_000.0), concurrent("c", 1.0)], Options::default());
        assert_eq!(decision, granted(&[("r", NOW, 1.0)], &["c"]));
    }
}
