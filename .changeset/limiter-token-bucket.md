---
"@listen-fire/engine-contracts": minor
"@listen-fire/engine": minor
---

A declared limit may carry `burst` beside `calls` and `per`: how many calls may go at once, a whole number from 1 to 95% of `calls` less one. `burstRefusal` says why a `burst` is refused, and the manifest's `WireDeclaredLimit` refuses it. `limiter.acquire`'s `limits[]` carry `burst`.

Every limiter keeps `calls` per `per` as a token bucket, not a rolling window: 95% of `calls` usable, a bucket of `burst` or a quarter of that, the rest refilled evenly. The engine's `MemoryLimiter` does (it takes `now` and `random` for tests), and `bucketOf`, `HEADROOM`, `BURST_SHARE` and `RETRY_SPREAD` are exported from `public/limiter`; `windowCost`, `inWindow`, `windowRetryAt` and `WindowCall` are removed. A refusal's `retryAt` gains up to a tenth of its wait at random. `limiterContractCases` changed with it: a limiter that passed the old cases fails the new ones.
