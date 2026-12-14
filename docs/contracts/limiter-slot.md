# The limiter slot's methods

Part of [the adapter protocol](adapter-protocol.md), version 2 (an addition within it; no version of its own).

A limiter module keeps a host's calls to modules and models inside the providers' limits. The host asks it before every call, and holds the call until it is granted. listen-fire ships one, `limiter=@builtin/memory` (the default), which keeps the limits in listen-fire's own process. A limiter shared by many hosts (Redis, a database) is a third-party module listen-fire starts (or reaches at its URL) and calls over adapter protocol 2.

The engine knows nothing of limits. Only the host asks.

## What one acquire counts

- Usually one call from the host to a module.
- For a module that declares `hostLimits`, one request from the module to its provider, retries included. The module asks the host's [limits door](adapter-protocol.md#kinds-settings-spend-and-the-hosts-models) before each one, and the host asks this slot on its behalf, under the caller it resolved for the call. The host then does not count the call itself.
- Either way the limiter sees the same `acquire`, `release` and `throttle`. Nothing here changes for a limiter, and a module never reaches one.

## Installing one

A folder in the project's externals folder, with an `lf-external.yaml`:

```yaml
name: acme_limits
kind: core
slot: limiter
command: [node, limiter.mjs]   # started in this folder
settings:                      # optional; prompted by `listen-fire connect acme_limits`
  - { name: url, label: the Redis URL, secret: true }
```

- `limiter=@lf/postgres` (`role-modules/limiter-postgres`) is one such module: the limits kept in Postgres, in a schema of its own (setting `schema`, default `lf_postgres_limiter`, created when it is opened), so every worker sharing the database shares one count. Its `url` setting is secret. It reads the database's clock, so hosts with drifting clocks agree.
- lf.yaml names it for the slot: `core: { limiter: acme_limits }`.
- `listen-fire connect acme_limits` asks its settings and opens it once.

## The envelope

The store slot's envelope ([store-slot.md](store-slot.md#the-envelope)): adapter protocol 2's HTTP, one request at a time. Instants are `Date.toISOString` strings.

## Methods

No method waits. A refusal says when to ask again; the host does the waiting.

| method | params | result |
|---|---|---|
| `limiter.open` | `{ settings: { [name]: string } }` | `null` |
| `limiter.acquire` | `{ key, cost, limits: [{ key, calls?, perMs?, burst?, concurrent? }], holdMs }` | `{ granted: true, permit }`, or `{ granted: false, retryAt }` |
| `limiter.release` | `{ permit }` | `null`; a permit released twice, or never given, changes nothing |
| `limiter.throttle` | `{ key, until }` | `null` |

- **`acquire`** is granted only when every one of `limits` has room and `key` is not throttled. Then the call counts in all of them at once. A refused call counts in none, so it spends no quota anywhere.
- **`limits[].key`** names the bucket a limit counts in. The host makes it from the module, the limit's scope and the scope's value (which credential, install or team). A limiter treats it as opaque.
- **`calls` per `perMs`** is a token bucket, sized the same way by every limiter (`bucketOf` in `@listen-fire/engine/public/limiter`, `bucket_of` in listen-fire's Rust):
  - 95% of `calls` are usable (`HEADROOM` is 0.05): margin for the vendor's clock and the network's delay.
  - The bucket holds `burst` tokens when the limit sends one. Otherwise it holds a quarter of the usable calls (`BURST_SHARE` is 0.25), and never less than one token.
  - The bucket refills evenly, by the usable calls less the bucket over each `perMs`, and by at least one.
  - A new bucket starts full. Tokens are kept as fractions, never rounded.
  - A call takes `cost` tokens. A call costing more than the bucket waits for a full bucket and empties it.
  - So no window of `perMs` passes as many tokens as the bucket plus the refill. With calls costing one, that is at most the bucket plus the refill, rounded up, less one, and never more than `calls`. Example: "900 a minute" holds 213.75 at once and refills 641.25 a minute; no minute passes more than 854.
  - A clock that goes back refills nothing until it passes the latest instant the bucket was reckoned at. A clock that steps back leaves a key refusing until the clock catches up only when its bucket is empty (holds fewer tokens than the call costs): tokens it still holds are spent as usual.
  - [`limiter-buckets.json`](../../packages/engine-contracts/conformance/limiter-buckets.json) lists sizes every limiter must reproduce.
- **`burst`** is how many calls may go at once: a whole number, at least 1, sent only with `calls`, and at most 95% of `calls` less one (reckoned in whole numbers: `100 × burst ≤ 95 × calls − 100`), so at least one call refills in each window. A limit of 1 or 2 calls takes no `burst`. A limiter refuses any other `burst` as `bad_request` (`burstRefusal` in `@listen-fire/engine-contracts`). A request without `burst` is sized by the default share, as a host that predates `burst` sends.
- **`limits[].key`** appears once in a request. A limiter refuses a request that names one bucket twice as `bad_request`.
- **Whole numbers.** `cost`, `calls`, `perMs` and `concurrent` are whole numbers from 1 to 9007199254740991 (the largest a float holds exactly). A limiter refuses any other as `bad_request`, with a fixed text naming the field (`limits[0].calls: expected a whole number from 1 to 9007199254740991`), as it refuses `calls` without `perMs`, or `perMs` without `calls`. A `calls`, `perMs`, `burst` or `concurrent` of `null` is read as absent.
- **`retryAt`** on a refusal is the earliest instant the call could be granted: for a rate limit, when the bucket holds enough tokens (now plus the tokens lacking over the refill rate); for a throttle, its end; for a concurrency limit, the soonest lapse of a permit holding a place in that bucket, or a second on when no release wakes the caller first. Where several refuse, the latest stands. A limiter then moves it later by up to a tenth of the wait, at random (`RETRY_SPREAD` is 0.1), so callers refused together do not all ask again at one instant. It is rounded up to the millisecond, and is at least a millisecond after the request. It is advice: a call asked again then may meet calls granted meanwhile.
- **`concurrent`**: at most that many permits held at once in the bucket.
- **`key`** (the request's own) is who the call is made as: where a provider's throttle lands.
- **`holdMs`**: a permit never released lapses after this long, so a crashed host frees its places.
- **`throttle`**: the provider asked for no call on `key` before `until`. Every `acquire` naming `key` is refused until then. It is how a vendor's wait reaches the limiter: a caller that meets a 429 throttles its own key for the wait the vendor asked (its `Retry-After`, seconds or an HTTP date, or Google's `RetryInfo`; `vendorWaitMs` in `@listen-fire/engine/public/limiter` reads them, clamped to 1–120 s), else for its own default (`throttleAfter`), and releases its permit rather than sleeping on it. The waiting is the host's, as for any refusal. **After a hold ends, a bucket holds at most one token and what a steady refill has made since the hold's end.** Whenever a key whose hold has ended acquires, each rate bucket that `acquire` names holds at most `1 + rate × (now − until)` tokens, and never more than it holds anyway. So the one retry the vendor invited goes at once and the rest at the steady rate: with a hold ended a second ago, "900 a minute" (a bucket of 213.75, 10.6875 tokens a second) passes 11 calls in that second, not 213. A hold never creates a token, so the bound of every window holds however many holds come. The cap does not depend on when the bucket was last granted from: a bucket idle before a hold still gives its one token at the hold's end, and holds that recur only cap the bucket, they never starve it. A bucket shared by several callers is capped whenever the held caller asks, whatever another caller did since the hold ended: another caller's burst is its own, and the held caller's calls still pass at one token and the refill. A limiter keeps a throttle's `until` after it ends, so the next `acquire` can tell; it may forget it once `1 + rate × (now − until)` is at least every bucket the key could name (the built in limiters forget it a week after its end).
- **A vendor's budget on a success closes the key early.** Vendors also report what is left on a success: Anthropic's `anthropic-ratelimit-{requests,tokens}-{remaining,reset}` and OpenAI's `x-ratelimit-{remaining,reset}-{requests,tokens}`. `vendorBudget` reads either family (a reset as an ISO timestamp, a duration such as `6m0s`, or seconds; the binding limit when several report; the reset clamped to 120 s ahead) and `budgetAfter` throttles the caller's key until the reset when `remaining` is 0, exactly as a 429 would, but before it. A count above zero does nothing: the bucket a limiter keeps is the module's declared budget, set on purpose, and the vendor's count is advisory (the key's other clients spend from it, and it is stale when read), so it never reshapes that bucket. The Anthropic module (`modules/anthropic`) and listen-fire's Rust Anthropic client call it on every successful response. No method is added: it is the `throttle` already there.
- **A throttle closes a caller, not a request.** `key` is the caller's: the module, then its credential, else its install (`throttleKey`). One throttle refuses every call made as that caller, by every host sharing the limiter, whatever limits each call names. A provider whose limits differ per zone or endpoint (Bright Data's SERP and Web Unlocker zones) is called as a distinct caller per zone (`@lf/web/serp`, `@lf/web/unlocker`), so one zone's 429 leaves the other open.
- Every request carries its limits. A limiter reads no manifest and keeps no configuration, so a new module, or a new limit on one, needs nothing from the limiter.

## The contract suite

[`contract.ts`](../../packages/movement-engine/services/limiter/contract.ts) holds every limiter to the same cases. `apps/cli` runs it over `listen-fire --contract-limiter` (listen-fire's built-in) and `listen-fire --contract-limiter-slot` (a test module filling a project's slot, `apps/cli/src/__test__/limiter_module/serve.ts`), in `limiter_contract.test.ts`. The platform's built-in passes the same cases in `services/limiter/__test__`. The cases are public (`limiterContractCases` in `@listen-fire/engine/public/testing`) for a limiter built outside this repository.

## Changes

- **Unreleased** (within adapter protocol 2): `calls` per `perMs` is a token bucket, not a rolling window, in listen-fire's built in limiter and the engine's (and the Postgres limiter, `limiter=@lf/postgres`): 95% of `calls` usable, a bucket of `burst` or a quarter of that, the rest refilled evenly over each `perMs`. `limits[].burst` is added (a module declares it beside `calls` and `per`), and a limiter refuses a `burst` out of bounds, a bucket named twice, or a `cost`, `calls`, `perMs` or `concurrent` that is not a whole number above 0, as `bad_request`. `retryAt` gains up to a tenth of its wait at random, rounded up to the millisecond. After a vendor's hold ends, a bucket holds at most `1 + rate × (now − until)` tokens when the held key asks. The contract suite's rate cases changed with it, so a limiter that passed the earlier cases fails these. The slot's methods are unchanged.
- **2026-10-23** (within adapter protocol 2): a vendor's exhausted budget, reported on a success, throttles the caller's key until its reset (`vendorBudget`, `budgetAfter`). The Anthropic module and listen-fire's Anthropic client do it. The slot's methods are unchanged.
- **2026-10-22** (within adapter protocol 2; replaced by the token bucket above): `calls` per `perMs` is a rolling window in every limiter (listen-fire's built-in, the engine's in process limiter, the Postgres limiter), not a token bucket; `retryAt` is when enough of the oldest calls leave the window. The contract suite holds a limiter to it (`a rolling window never holds more than the declared calls`). The slot's methods are unchanged.
- **2026-10-22** (within adapter protocol 2): `throttle` is named as the intake for a vendor's wait, and the key's granularity is the caller's. The Anthropic module, `@lf/affinity` and `@lf/web` throttle on a 429. The slot's methods are unchanged.
- **2026-10-20** (within adapter protocol 2): a module that declares `hostLimits` is counted per provider request at the host's limits door, not per call. The slot's methods are unchanged.
- **2026-10-19** (within adapter protocol 2): the methods ride adapter protocol 2's HTTP; the stdin/stdout JSON-RPC wire is retired.
- **2026-10-18** (within adapter protocol 2): the limiter slot, its wire, and process modules filling it.
