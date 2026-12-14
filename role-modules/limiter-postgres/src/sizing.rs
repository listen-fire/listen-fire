//! How a declared rate becomes a token bucket, and the instant a refusal names: the rules every
//! limiter keeps (docs/contracts/limiter-slot.md), here as listen-fire's own limiter keeps them
//! (`bucket_of`, `burst_bound` and `spread_retry_at` in crates/lf/src/limiter.rs), in the same
//! order of floating point operations, so the three limiters agree to the bit. The database
//! keeps the bucket and decides (limiter.rs); this is what the module sends it and how it reads
//! the answer. No bindings: tested on the host target.

use serde_json::Value;

/// The share of a declared `calls` left unused: margin for the vendor's clock and the network's delay.
pub const HEADROOM: f64 = 0.05;
/// The share of the usable calls that may go at once, where a limit declares no `burst`.
pub const BURST_SHARE: f64 = 0.25;
/// A refusal's `retryAt` comes up to this share of its wait later, at random, so the callers it
/// refused do not all ask again at one instant.
pub const RETRY_SPREAD: f64 = 0.1;

/// At most `calls` in any `per_ms`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rate {
    pub calls: u64,
    pub per_ms: u64,
    /// The bucket's size in calls, where the module declared one (`burst_bound`).
    pub burst: Option<u64>,
}

/// A rate's bucket: what may go at once, what refills over one window, and so how fast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BucketSize {
    pub bucket: f64,
    pub refill: f64,
    pub rate_per_ms: f64,
}

/// 95% of `calls` are usable; the bucket is `burst`, else a quarter of them, and at least one
/// token, or a call costing one could never pass; the rest refill over each `per_ms`, at least
/// one, so a limit always refills. Fractions are kept.
pub fn bucket_of(rate: &Rate) -> BucketSize {
    let calls = rate.calls as f64;
    let usable = calls - calls * HEADROOM;
    let bucket = rate.burst.map_or_else(|| (usable * BURST_SHARE).max(1.0), |burst| burst as f64);
    let refill = (usable - bucket).max(1.0);
    BucketSize { bucket, refill, rate_per_ms: refill / rate.per_ms as f64 }
}

/// A limit's `burst` as the wire gives it beside its `calls`, held to `burst_bound`, with the
/// texts of listen-fire's `burst_of`.
pub fn burst_of(calls: Option<u64>, burst: Option<&Value>) -> Result<Option<u64>, String> {
    let burst = match burst {
        None | Some(Value::Null) => return Ok(None),
        Some(burst) => burst,
    };
    let Some(calls) = calls else { return Err("burst: goes with `calls` and `per`".into()) };
    let burst = burst.as_u64().ok_or_else(|| format!("burst: expected a whole number above 0, got {burst}"))?;
    burst_bound(calls, burst)?;
    Ok(Some(burst))
}

/// A `burst` leaves at least one call of refill in a window: at most 95% of `calls` less one,
/// reckoned in whole numbers so every limiter agrees at the edge.
pub fn burst_bound(calls: u64, burst: u64) -> Result<(), String> {
    if burst < 1 {
        return Err(format!("burst: expected a whole number above 0, got {burst}"));
    }
    let most = (95 * u128::from(calls)).saturating_sub(100) / 100;
    if most < 1 {
        return Err(format!("burst: a limit of 1 or 2 calls takes no burst, and this one has {calls}"));
    }
    if u128::from(burst) > most {
        return Err(format!("burst: {burst} is above {most}, the most a limit of {calls} calls takes (95% of calls, less one)"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Limit {
    pub key: String,
    pub rate: Option<Rate>,
    pub concurrent: Option<f64>,
}

/// `limiter.acquire`'s params.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitRequest {
    pub key: String,
    pub cost: f64,
    pub limits: Vec<Limit>,
    pub hold_ms: f64,
}

/// A refusal reckoned by the database's clock: the earliest instant a grant could come, and the
/// instant the statement ran.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Refusal {
    pub earliest: f64,
    pub now: f64,
}

/// The instant a refusal names, in whole epoch milliseconds: the earliest a grant could come,
/// moved later by `random` (in [0, 1)) of RETRY_SPREAD of the wait, rounded up so it is never
/// early, and at least a millisecond after the statement ran: a token short by a rounding error
/// would otherwise name the instant it was asked, and its caller would ask again at once.
pub fn retry_at(Refusal { earliest, now }: Refusal, random: f64) -> f64 {
    let spread = earliest + random * RETRY_SPREAD * (earliest - now).max(0.0);
    spread.max(now + 1.0).ceil()
}

/// A number in [0, 1) from the system's random source; 0 (no spread) if it gives none.
pub fn random_unit() -> f64 {
    let mut word = [0u8; 8];
    match getrandom::fill(&mut word) {
        Ok(()) => (u64::from_le_bytes(word) >> 11) as f64 / (1u64 << 53) as f64,
        Err(_) => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table every limiter sizes its buckets by: listen-fire's tests, the module kit's and
    /// the TypeScript limiter's read it too.
    fn shared_sizes() -> Value {
        serde_json::from_str(include_str!("../../../packages/engine-contracts/conformance/limiter-buckets.json")).unwrap()
    }

    #[test]
    fn every_bucket_in_the_shared_table_is_sized_as_the_table_says() {
        let table = shared_sizes();
        assert_eq!((table["headroom"].as_f64(), table["burstShare"].as_f64()), (Some(HEADROOM), Some(BURST_SHARE)));
        let sizes = table["sizes"].as_array().unwrap();
        assert!(sizes.len() >= 10);
        for size in sizes {
            let rate = Rate { calls: size["calls"].as_u64().unwrap(), per_ms: size["perMs"].as_u64().unwrap(), burst: size["burst"].as_u64() };
            let sized = bucket_of(&rate);
            assert!((sized.bucket - size["bucket"].as_f64().unwrap()).abs() < 1e-9, "{size}: bucket {}", sized.bucket);
            assert!((sized.refill - size["refill"].as_f64().unwrap()).abs() < 1e-9, "{size}: refill {}", sized.refill);
            assert_eq!(sized.rate_per_ms, sized.refill / rate.per_ms as f64, "{size}");
            assert_eq!((sized.bucket + sized.refill).ceil() - 1.0, size["mostInWindow"].as_f64().unwrap(), "{size}");
        }
    }

    #[test]
    fn every_burst_in_the_shared_table_is_refused_as_the_table_says() {
        for case in shared_sizes()["bursts"].as_array().unwrap() {
            let refused = case["refused"].as_bool().unwrap();
            assert_eq!(burst_of(case["calls"].as_u64(), Some(&case["burst"])).is_err(), refused, "{case}");
        }
        assert_eq!(burst_of(Some(900), None), Ok(None));
        assert_eq!(burst_of(Some(900), Some(&Value::Null)), Ok(None));
        assert_eq!(burst_of(None, Some(&Value::from(3))).unwrap_err(), "burst: goes with `calls` and `per`");
    }

    #[test]
    fn a_refusal_names_the_earliest_grant_rounded_up_and_never_less_than_a_millisecond_on() {
        assert_eq!(retry_at(Refusal { earliest: 1_000_400.2, now: 1_000_000.0 }, 0.0), 1_000_401.0);
        // A token short by a rounding error: the earliest grant is the instant asked.
        assert_eq!(retry_at(Refusal { earliest: 1_000_000.0, now: 1_000_000.0 }, 0.0), 1_000_001.0);
        assert_eq!(retry_at(Refusal { earliest: 1_000_000.3, now: 1_000_000.25 }, 0.0), 1_000_002.0, "at least now + 1, rounded up");
        // An instant already past (a throttle read late) is never named.
        assert_eq!(retry_at(Refusal { earliest: 999_000.0, now: 1_000_000.0 }, 0.9), 1_000_001.0);
    }

    #[test]
    fn a_refusals_retry_at_gains_up_to_a_tenth_of_its_wait_at_random() {
        let refusal = Refusal { earliest: 1_001_000.0, now: 1_000_000.0 };
        assert_eq!(retry_at(refusal, 0.0), 1_001_000.0);
        assert_eq!(retry_at(refusal, 0.5), 1_001_050.0);
        assert_eq!(retry_at(refusal, 0.999), 1_001_100.0);
        for _ in 0..100 {
            let random = random_unit();
            assert!((0.0..1.0).contains(&random), "{random}");
        }
    }
}
