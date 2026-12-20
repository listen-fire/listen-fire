# The limiter slot's methods

Part of [the adapter protocol](adapter-protocol.md), version 2 (an addition within it; no version of its own).

A limiter module keeps a host's calls to modules and models inside the providers' limits. The host asks it before every call, and holds the call until it is granted. listen-fire ships one, `limiter=@builtin/memory` (the default), which keeps the limits in listen-fire's own process. A limiter shared by many hosts is a module: `limiter=@lf/postgres`, installed from the registry and kept in listen-fire's process ([a module that fills a role](role-modules.md)), or a module of your own that listen-fire starts (or reaches at its URL) and calls over adapter protocol 2 (Redis, a database).

The engine knows nothing of limits. Only the host asks.

## What one acquire counts

- Usually one call from the host to a module.
- For a module that declares `hostLimits`, one request from the module to its provider, retries included. The module asks the host's [limits door](adapter-protocol.md#kinds-settings-spend-and-the-hosts-models) before each one, and the host asks this slot on its behalf, under the caller it resolved for the call. The host then does not count the call itself.
- Either way the limiter sees the same `acquire`, `release` and `throttle`. Nothing here changes for a limiter, and a module never reaches one.

## Installing one

A limiter shared by every worker is `limiter=@lf/postgres`, an installed module (`role-modules/limiter-postgres`). It keeps the limits in Postgres, in a schema of its own, so every worker sharing the database shares one count. It reckons buckets, holds and waits by the database's clock, and the wire carries lengths of time, not instants, so a host whose clock is off the database's holds and waits as long as one whose clock is right. Three steps, in the project:

```
listen-fire add limiter=@lf/postgres
listen-fire connect limiter=@lf/postgres      # asks for url; schema and lf_tls_roots are optional, so --setting gives them; creates its two tables
```

```yaml
core: { limiter: "@lf/postgres" }              # in lf.yaml
```

- `url` is the database's address and is secret. `schema` is optional and defaults to `lf_postgres_limiter`. `lf_tls_roots` is optional, a PEM file of the certificate authorities that check the database's certificate in place of the web's.
- On a platform that keeps no state, set the entry from the environment: `LF_SECRET__LIMITER_POSTGRES__MODULE=limiter=@lf/postgres` and `LF_SECRET__LIMITER_POSTGRES__URL`, and run `connect` once ([deploy/lf](../../deploy/lf/README.md)).
- [A module that fills a role](role-modules.md) says how listen-fire checks, loads and keeps it, and [the lent connection](lent-connection.md) says how it reaches the database.
- [Running a fleet on it](#running-a-fleet-on-it) says what a bucket gives a fleet, and what to do with the tables of the Node limiter it replaces.

A limiter of your own, written outside this repository, is a folder in the project's externals folder, with an `lf-external.yaml`:

```yaml
name: acme_limits
kind: core
slot: limiter
command: [node, limiter.mjs]   # started in this folder
settings:                      # optional; a setting not marked optional is asked by `listen-fire connect acme_limits`
  - { name: url, label: the Redis URL, secret: true }
```

- lf.yaml names it for the slot: `core: { limiter: acme_limits }`.
- `listen-fire connect acme_limits` asks the settings that are not optional and opens it once.

## The envelope

The store slot's envelope ([store-slot.md](store-slot.md#the-envelope)): adapter protocol 2's HTTP, one request at a time. No instant crosses this slot's wire: a length of time is a whole number of milliseconds (`forMs`, `retryAfterMs`).

## Methods

No method waits. A refusal says how long until it is worth asking again; the host does the waiting.

| method | params | result |
|---|---|---|
| `limiter.open` | `{ settings: { [name]: string } }` | `null` |
| `limiter.acquire` | `{ key, cost, limits: [{ key, calls?, perMs?, burst?, concurrent? }], holdMs }` | `{ granted: true, permit }`, or `{ granted: false, retryAfterMs }` |
| `limiter.release` | `{ permit }` | `null`; a permit released twice, or never given, changes nothing |
| `limiter.throttle` | `{ key, forMs }` | `null` |

- **Lengths of time, not instants, cross the wire.** A limiter module may keep another clock than its host's: `limiter=@lf/postgres` reads the database's. An instant read by the other side's clock moves a hold or a wait by the gap between the two clocks. So a throttle says how long (`forMs`) and a refusal says how long (`retryAfterMs`), both whole numbers of milliseconds, and each side turns one into an instant by its own clock. A limiter in the host's own process (listen-fire's built in limiter, the engine's `MemoryLimiter`, the contract cases) keeps instants: one clock.
- **A limiter or a host of the wire before 0.18.0 is refused by name.** It sent instants (`retryAt`, `until`). A host refuses a refusal with no `retryAfterMs`: `a refusal with no retryAfterMs: the limiter speaks the limiter slot's wire of before 0.18.0 (retryAt, an instant) and must be rebuilt for 0.18.0`. A limiter refuses a throttle with no `forMs` as `bad_request`: `forMs: missing: the host speaks the limiter slot's wire of before 0.18.0 (until, an instant) and must be upgraded to 0.18.0`. Neither is ever read as no wait. The slot has no version of its own: this is how either side tells.

A throttle for 30 seconds, as listen-fire sends it to `limiter=@lf/postgres` (the envelope's `settings` are the module's own; the URL is left out here):

```json
{"protocolVersion":"2","method":"limiter.throttle","cacheScopeId":"<slot>","params":{"key":"@acme/crm|throttle|alice","forMs":30000},"settings":{"schema":"lf_postgres_limiter","url":"…"},"hostRelease":"0.18.0"}
```

The module answers `{"ok":true,"result":null}`. A refusal of an acquire, as `limiter=@lf/postgres` answers it when the bucket holds its next token 421 ms on:

```json
{"ok":true,"result":{"granted":false,"retryAfterMs":421}}
```

The host waits 421 ms by its own clock, then asks again.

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
- **`retryAfterMs`** on a refusal is how long from the limiter's now until the earliest instant the call could be granted, a whole number from 0 to 9007199254740991. That instant is: for a rate limit, when the bucket holds enough tokens (now plus the tokens lacking over the refill rate); for a throttle, its end; for a concurrency limit, the soonest lapse of a permit holding a place in that bucket, or a second on when no release wakes the caller first. Where several refuse, the latest stands. A limiter then moves it later by up to a tenth of the wait, at random (`RETRY_SPREAD` is 0.1), so callers refused together do not all ask again at one instant. It is rounded up to the millisecond, and is at least a millisecond after the request. Nothing else bounds it: a host waits what the limiter says. It is advice: a call asked again then may meet calls granted meanwhile.
- **`concurrent`**: at most that many permits held at once in the bucket.
- **`key`** (the request's own) is who the call is made as: where a provider's throttle lands.
- **`holdMs`**: a permit never released lapses after this long, so a crashed host frees its places. A request without one, or with `null`, is refused as `bad_request` (`holdMs: expected a whole number from 1 to 9007199254740991`), by every limiter.
- **`throttle`**: the provider asked for no call on `key` for `forMs` milliseconds, a whole number from 1 to 9007199254740991. A host sends from 1 s to 120 s for a wait a vendor or a module named (`vendorWaitMs`, and listen-fire's `wait_ends`; the two bounds are in [`vendor-wait.json`](../../packages/engine-contracts/conformance/vendor-wait.json)), and sends nothing for a hold that has already ended. The limiter holds the key until its own now plus `forMs` (`until` below).
  - **What it does.** Every `acquire` naming `key` is refused until then.
  - **How a vendor's wait reaches the limiter.** A caller that meets a 429 throttles its own key for the wait the vendor asked, and releases its permit rather than sleeping on it. The waiting is the host's, as for any refusal.
  - **Where the wait is read from.** The vendor's `Retry-After` (seconds or an HTTP date) or Google's `RetryInfo`, which `vendorWaitMs` in `@listen-fire/engine/public/limiter` reads, clamped to 1 to 120 s. Else the caller's own default (`throttleAfter`).
  - **After a hold ends, a bucket holds at most one token and what a steady refill has made since the hold's end.** Whenever a key whose hold has ended acquires, each rate bucket that `acquire` names holds at most `1 + rate × (now − until)` tokens, and never more than it holds anyway.
  - **Example.** With a hold ended a second ago, "900 a minute" (a bucket of 213.75, 10.6875 tokens a second) passes 11 calls in that second, not 213. The one retry the vendor invited goes at once and the rest at the steady rate.
  - **The bound of every window holds.** A hold never creates a token, however many holds come.
  - **The cap does not depend on when the bucket was last granted from.** A bucket idle before a hold still gives its one token at the hold's end, and holds that recur only cap the bucket, they never starve it.
  - **A shared bucket is capped whenever the held caller asks,** whatever another caller did since the hold ended: another caller's burst is its own, and the held caller's calls still pass at one token and the refill.
  - **The held caller's first grant lowers the shared bucket for everyone who shares it.** On "900 a minute" it falls from about 213 tokens to at most the refill since the hold's end, so another caller of that bucket finds it nearly empty. That is deliberate: a vendor's "slow down" on a shared limit is taken as true of the shared budget.
  - **A limiter keeps a throttle's `until` after it ends,** so the next `acquire` can tell. It may forget it once `1 + rate × (now − until)` is at least every bucket the key could name. The built in limiters forget it seven days after its end, and `limiter=@lf/postgres` keeps it for as long as its schema lives.
  - **A built in limiter that has forgotten a hold lifts its cap.** For a limit whose bucket takes longer than seven days to refill, such as 1000 calls per 30 days, the cap is gone once the week has passed.
- **A vendor's budget on a success closes the key early.** Vendors also report what is left on a success: Anthropic's `anthropic-ratelimit-{requests,tokens}-{remaining,reset}` and OpenAI's `x-ratelimit-{remaining,reset}-{requests,tokens}`. `vendorBudget` reads either family (a reset as an ISO timestamp, a duration such as `6m0s`, or seconds; the binding limit when several report; the reset clamped to 120 s ahead) and `budgetAfter` throttles the caller's key until the reset when `remaining` is 0, exactly as a 429 would, but before it. A count above zero does nothing: the bucket a limiter keeps is the module's declared budget, set on purpose, and the vendor's count is advisory (the key's other clients spend from it, and it is stale when read), so it never reshapes that bucket. The Anthropic module (`packages/anthropic`) calls it on every successful response. No method is added: it is the `throttle` already there.
- **A throttle closes a caller, not a request.** `key` is the caller's: the module, then its credential, else its install (`throttleKey`). One throttle refuses every call made as that caller, by every host sharing the limiter, whatever limits each call names. A provider whose limits differ per zone or endpoint (Bright Data's SERP and Web Unlocker zones) is called as a distinct caller per zone (`@lf/web/serp`, `@lf/web/unlocker`), so one zone's 429 leaves the other open.
- Every request carries its limits. A limiter reads no manifest and keeps no configuration, so a new module, or a new limit on one, needs nothing from the limiter.

## The contract suite

[`contract.ts`](../../packages/movement-engine/services/limiter/contract.ts) holds every limiter to the same cases. `apps/cli` runs it over `listen-fire --contract-limiter` (listen-fire's built-in) and `listen-fire --contract-limiter-slot` (a test module filling a project's slot, `apps/cli/src/__test__/limiter_module/serve.ts`), in `limiter_contract.test.ts`. `limiter=@lf/postgres` runs the same cases against a real Postgres in `apps/cli/src/__test__/integration/limiter_module_postgres.test.ts`. The platform's built-in passes the same cases in `services/limiter/__test__`. The cases are public (`limiterContractCases` in `@listen-fire/engine/public/testing`) for a limiter built outside this repository.

**If you wrote your own limiter, these cases are new or changed in 0.18, and a limiter that passed the earlier nine fails them.** There are 17 cases now.

- **Replaced.** `a rate limit grants that many per window` is now `a rate limit grants its bucket at once, then refuses until one token refills, and says when`: "20 a minute" grants 4 at once (a bucket of 4.75), and the refusal says how long until the fifth token is whole. `a rolling window never holds more than the declared calls` is now `no window of a rate limit passes more than its calls, and callers retrying get the bucket plus the refill`: three callers on "10 per 2 s" ask again when each refusal says, for ten windows. No window may hold more than 9 grants. The total must not fall more than two short of the bucket plus the refill up to the case's end. A caller told to wait asks again when told, if that falls within the ten windows, so a limiter that stops granting fails the case, however long the wait it names.
- **Bucket sizes.** `a call costing more than the bucket waits for a full bucket, and empties it`, and `a limit with a rate and a concurrency part holds a call to both, and a refusal for one spends nothing of the other`. The cases that count a rate (`a call costing more counts for more`, `a refused call spends nothing in its other limits`) use the bucket's numbers.
- **`burst`.** `a declared burst sizes the bucket, and a burst the limit cannot hold is refused as bad_request`: "900 a minute" accepts a `burst` of 854 and refuses 855, 0 and 1.5, and a `burst` on a limit of 2 calls, or without `calls`, is refused. "20 a minute" with a `burst` of 18 grants 18 at once. `a burst of null is read as no burst`.
- **Whole numbers.** `a number that is not a whole number above 0, within the safe integers, is refused as bad_request, and so is a rate half given, a key named twice, a key that is not a text, a holdMs below 1 and a burst the contract refuses` runs a shared table of 35 refused requests ([`limiter-buckets.json`](../../packages/engine-contracts/conformance/limiter-buckets.json), `refusedRequests`) and holds a limiter to each text.
- **After a hold ends.** Three cases:
  - `after a hold ends, calls resume at the steady rate: at most one token at its end, refilled from then`: on "20 per 2 s", one call, a 2 second hold and three callers asking as fast as they can, no grant before the hold ends, at most 2 within one token's refill after it, at most 15 within 2 seconds, and at least 12, so a limiter that never resumes fails.
  - `a bucket that refilled before a short hold grants one call at the hold's end`: on "2 per 2 s", one call, 2.2 seconds idle, a 0.4 second hold; the next call goes within 100 ms of the hold's end.
  - `a shared bucket is capped when the held caller asks, whatever another caller did since the hold ended`: on "100 per 2 s", caller B is granted once after caller A's hold, then A asks as fast as it can for 0.5 seconds and gets at most one token and the refill.
- **Unchanged:** `a call under no limit is granted…`, `a concurrency limit grants that many at once…`, `a throttle refuses its key until then, and no other key`, `limits on different buckets are counted apart` and `a permit never released lapses after its hold`.

## Running a fleet on it

You run ten workers that call a vendor that allows 900 calls a minute. A limit of `calls` per `per` is a token bucket, not a window of 900.

- **Usable calls** are 95% of `calls`: 855 of 900. The rest is margin for the vendor's clock and the network.
- **The bucket** is a quarter of the usable calls, unless the module declares `burst`: 213.75 for "900 a minute". It starts full, and a call takes one token.
- **`burst`** is how many calls may go at once. It is a whole number, at least 1, sent only with `calls`, and at most the usable calls less one. For "900 a minute" a `burst` of 854 is accepted and 855 is refused, and a limit of 1 or 2 calls takes none.
- **The refill** is the usable calls less the bucket, spread evenly over each `per`: 641.25 a minute for "900 a minute", one token every 93.57 ms.
- **The bound.** No window of `per` passes more than the bucket plus the refill, rounded up, less one, and never more than `calls`. "900 a minute" sends 213 at once, then 641.25 a minute, and never more than 854 in any minute.
- **A refused call is told how long to wait:** until the bucket holds a token, plus up to 10% of that wait at random, so ten workers refused together do not all ask again at once.
- **A long loop is slower.** 5,000 calls under "900 a minute" take about 7.5 minutes: the first 213 go at once, and the other 4,787 follow at 641.25 a minute. A limit of 900 a minute that sent 900 at once would take about 5.
- **After a vendor's hold ends,** calls resume at the steady rate, not with a full bucket. With a hold ended a second ago, "900 a minute" passes 11 calls in that second, not 213 ([the rule](#methods), under `throttle`).

### What the Postgres limiter keeps

`limiter=@lf/postgres` keeps two tables in its schema (`lf_postgres_limiter` unless the `schema` setting says another): `limits`, one row per limit with its bucket, and `throttles`, one row per throttled key. Instants are milliseconds by the database's clock.

**The tables of the Node limiter that came before it stay.** The module never reads, changes or drops them. In the same schema, the Node limiter kept `buckets`, `calls` (a rolling window's calls) and `permits`. Once every worker runs the module, an operator who wants them gone runs, with the schema name the `schema` setting gives:

```sql
drop table lf_postgres_limiter.buckets, lf_postgres_limiter.calls, lf_postgres_limiter.permits;
```

Drop the three tables and not the schema: the module's own two tables are in it. `throttles` is shared: the Node limiter's table has the same shape, and the module reads and writes it.

### While two releases run at once

During an upgrade a fleet runs two kinds of worker for a while, and they count in different places.

- **The Node limiter and the module do not share counts.** The Node limiter counts a rolling window in `calls` and concurrent places in `permits`. The module counts a bucket in `limits`. A worker on the Node limiter and a worker on the module each stay within their own limit, and together they can pass the sum of the two: for "900 a minute", up to 900 in a minute from the old workers and up to 854 from the new ones. They do share `throttles`, so a vendor's "slow down" set by either is seen by both.
- **A fleet that moves one worker at a time** sees that sum for as long as both kinds run, an hour if it takes an hour, and nothing more once the last worker has moved. A concurrency limit of 4 is also held 4 places by each kind. Moving the workers in a short stretch keeps the time short.
- **Two releases of one module that declare a limit differently** run it at the smaller bucket and the smaller rate from the first call of the release that declares less. Each row keeps the bucket and the rate it was last sent, and when. A smaller value sent within the last window `per` stands against a larger one. With "90 per 6 s" declared with the default bucket by one release and with a `burst` of 84 by the other, both asking at once passed 22 a window where 85 is the bound, in the test that ran it. A release that has not asked for a whole window no longer holds the other down.
  - **A window that began before the smaller declaration can still hold grants the larger one made.** Grants already made are not taken back. Example: one release declares "900 a minute" and has spent its bucket, 213 calls, when another declares "300 a minute" (a bucket of 71.25, at most 284 in a minute). From that call on, the row holds at most the smaller bucket and refills at the smaller rate, 213.75 a minute. So a minute that holds the arrival can pass about 427: the 213 already granted, and about 214 refilled after. A minute that starts after the arrival passes at most 284, the smaller declaration's own bound. (Reckoned from the bucket's sizes, not measured.)

## Changes

- **0.18.0** (within adapter protocol 2): lengths of time, not instants, cross the wire. `limiter.throttle` takes `{ key, forMs }` where it took `{ key, until }`, and a refusal is `{ granted: false, retryAfterMs }` where it was `{ granted: false, retryAt }`, because a limiter module may keep another clock than its host's. A host refuses a refusal with no `retryAfterMs`, and a limiter refuses a throttle with no `forMs`, each naming the wire of before 0.18.0. A limiter module of the earlier wire must be rebuilt.
- **Unreleased** (within adapter protocol 2): `calls` per `perMs` is a token bucket, not a rolling window, in listen-fire's built in limiter and the engine's (and the Postgres limiter, `limiter=@lf/postgres`): 95% of `calls` usable, a bucket of `burst` or a quarter of that, the rest refilled evenly over each `perMs`. `limits[].burst` is added (a module declares it beside `calls` and `per`), and a limiter refuses a `burst` out of bounds, a bucket named twice, or a `cost`, `calls`, `perMs`, `concurrent` or `holdMs` that is not a whole number above 0, or a limit's `key` that is not a text, as `bad_request`. `retryAt` gains up to a tenth of its wait at random, rounded up to the millisecond. After a vendor's hold ends, a bucket holds at most `1 + rate × (now − until)` tokens when the held key asks. The built in limiters forget a hold seven days after its end. The contract suite has 17 cases, eight new and two replaced ([the cases](#the-contract-suite)), so a limiter that passed the earlier cases fails these. The Postgres limiter that ran as a Node process is replaced by `limiter=@lf/postgres`, an installed module that counts the same bucket and the same rule after a hold; it leaves the old limiter's tables in place ([Running a fleet on it](#running-a-fleet-on-it)). The slot's methods are unchanged.
- **2026-10-23** (within adapter protocol 2): a vendor's exhausted budget, reported on a success, throttles the caller's key until its reset (`vendorBudget`, `budgetAfter`). The Anthropic module does it. The slot's methods are unchanged.
- **2026-10-22** (within adapter protocol 2; replaced by the token bucket above): `calls` per `perMs` is a rolling window in every limiter (listen-fire's built-in, the engine's in process limiter, and the Postgres limiter that then ran as a Node process), not a token bucket; `retryAt` is when enough of the oldest calls leave the window. The contract suite holds a limiter to it (`a rolling window never holds more than the declared calls`). The slot's methods are unchanged.
- **2026-10-22** (within adapter protocol 2): `throttle` is named as the intake for a vendor's wait, and the key's granularity is the caller's. The Anthropic module, `@lf/affinity` and `@lf/web` throttle on a 429. The slot's methods are unchanged.
- **2026-10-20** (within adapter protocol 2): a module that declares `hostLimits` is counted per provider request at the host's limits door, not per call. The slot's methods are unchanged.
- **2026-10-19** (within adapter protocol 2): the methods ride adapter protocol 2's HTTP; the stdin/stdout JSON-RPC wire is retired.
- **2026-10-18** (within adapter protocol 2): the limiter slot, its wire, and process modules filling it.
