# @listen-fire/dealroom

## 0.14.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.14.0

### Minor Changes

- cbb7bf5: Four numbers of the Dealroom module are now settings, with today's number as the default: `poll_pages` (20 pages of rounds a poll reads), `retry_budget_seconds` (90), `rate_limit_wait_seconds` (1) and `request_interval_ms` (250). A request that gives up after its waits now says the setting that raises the budget. Give them at connect with `--setting`.

### Patch Changes

- Updated dependencies [6b52705]
- Updated dependencies [15e4f77]
- Updated dependencies [b5ab3de]
- Updated dependencies [ea5c7cc]
- Updated dependencies [9fd77df]
- Updated dependencies [285d77f]
- Updated dependencies [1e579b2]
- Updated dependencies [ea63f98]
- Updated dependencies [f91b3b3]
- Updated dependencies [00369b7]
- Updated dependencies [5c8bef7]
- Updated dependencies [12d310e]
- Updated dependencies [bdf5112]
- Updated dependencies [4f0cd51]
- Updated dependencies [3a51c8b]
- Updated dependencies [585ff7e]
- Updated dependencies [86c3563]
  - @listen-fire/module-kit@0.18.0
- 07cedd2: Dealroom's Companies, Investors and People collections declare that Dealroom searches them, as Funding Rounds already did. `listen-fire` reads a collection's abilities from the module's entry point, and those three entry points said nothing, so it took a `WHERE`, an `ORDER BY` and a `LIMIT` over them as its own work, and the check warned that every run reads the whole collection. They now reach Dealroom's search, as the module's description of them says.
- 0283be6: listen-fire now runs Dealroom inside itself as a WebAssembly module, so a project that connects `@lf/dealroom` no longer needs Node to run it. Your programs read and listen to Dealroom as before, with these changes:
  
  - A request that fails with a server error or a lost connection is tried up to four times before the run fails. It was tried once.
  - After a "slow down" answer the module waits what Dealroom's `Retry-After` asks, and at least one second. A call fails at once when the waits would pass 90 seconds in all. Each wait used to be cut to 30 seconds.
  - The answer that means your API key has spent its allowance is still not tried again.
  - A call that fails after its retries reports the module kit's retry error, where it reported Dealroom's own.
  - A refused API key names the `@lf/dealroom` credential to check.
- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.13.3

### Patch Changes

- f03e5cb: A walk with a WHERE and a `LIMIT` stops at the limit only when Dealroom applied every test of the WHERE exactly (stage, status, type, gender and round with `==` or `IN`, the flags, `Launch Year` bounds, and the company terms a walk of `Funding Rounds` stamps). A test Dealroom matches by its hierarchy or loosely (`Industries`, `Locations`) now returns every loose match, and the engine keeps the first that pass. Before, `LIMIT 5` with such a test could answer fewer than five records while more matched.
  
  The error for a read that passes 10,000 rows names the remedy that works: a WHERE in a form Dealroom applies (`==` or `IN` on `Growth Stage`).
- 04cc46b: `"fintech" IN c.Industries` (a literal tested against a list field) is sent to Dealroom as the same search `c.Industries == "fintech"` sent, instead of fetching every company and filtering them in the engine.
  
  The catalog and the errors name `List.includes(c.Industries, "fintech")` where they named the retired `CONTAINS`.
  
  A walk of `Funding Rounds` written by an older core as `` "Europe" IN r.`Company Locations` `` (or the same on `Company Industries`, alone or in an OR) now stamps the terms Dealroom matched on each round, as `` List.includes(r.`Company Locations`, "Europe") `` does. Before, the engine's check of the WHERE dropped every round Dealroom matched by its hierarchy (a company in Berlin for "Europe").
- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.
- Updated dependencies [b31f04c]
- Updated dependencies [2e401e5]
- Updated dependencies [dd1d98e]
- Updated dependencies [9293add]
- Updated dependencies [626f59e]
- Updated dependencies [e228da3]
- Updated dependencies [b1784b5]
- Updated dependencies [ab76c34]
- Updated dependencies [ab76c34]
- Updated dependencies [72e3623]
  - @listen-fire/module-kit@0.16.0

## 0.13.2

### Patch Changes

- 134ef2f: The core peer floor is now `>=0.13.0`. The handbook section's text is written for the 0.13 catalog, which a 0.12 core cannot read, so the range admitted a core its examples cannot be checked against.

## 0.13.1

### Patch Changes

- 4516899: A run fired by a polled record walks its edges again: a Dealroom round's `Company` and `Investors`, an Evertrace list entry's `Signal` and a signal's `Experiences` and `Educations`. The arrival's landing carries the record as the provider sent it, with the named fields over it.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.13.0

### Minor Changes

- b12a366: Dealroom funding rounds arrive on the `Funding Rounds` edge, readable and listenable, polled every ten minutes (lf.yaml `pollEvery` overrides it for a connection): ``listen to dealroom-[r:`Funding Rounds` WHERE r.Round IN ["SERIES A"] AND r.`Company Locations` CONTAINS "Germany"]-> fire f``. Each round Dealroom records after the listen began arrives once, with `occurredAt` and `about` the company that raised it; a round corrected afterwards does not arrive again. Two new fields, `Company Industries` and `Company Locations` (the industries, and the cities and countries, of the company that raised), are owned scalars Dealroom judges (`DealroomIndustry`, `DealroomLocation`: its vocabulary has regions a round never lists) and take `contains` and `containsAny` (an OR of CONTAINS, any of several); they and `Round` reach Dealroom's own terms filters, on a walk of `Funding Rounds` as on a listen, and the module judges the rest of the taken filter itself. A walk asks an OR of terms one term at a time, and each round carries the terms it was found by, so the engine's own check of the WHERE agrees; two such conjuncts on one field fail the walk and the listen by name, since Dealroom matches any of a field's terms, never all. A round has an `Id`, its identity. It declares how a 0.12 `listen to dealroom { rounds, industries, hq_locations }`, with `events: ["funding_round"]` or without, becomes this (`listenSettingsBecome`) and no longer declares `listenConfig`, a `fires` edge or event types. Adapter protocol 2.6.

### Patch Changes

- 16e3776: A module's `poll` takes an edge's input alone (`PollEdgeInput`) and answers its arrivals (`PollEdgeAnswer`); `PollInput` and `PollAnswer` are gone from the kit, and a 0.12 settings poll's input reaches no module. Dealroom, Evertrace, GitHub, Gmail, Granola and System no longer refuse that input themselves. The in-process `Adapter.ensureEventSubscription` takes an edge's subscription; removing and refreshing one still take a 0.12 settings listen's webhook, so a host can remove it.
- Updated dependencies [4c09d6a]
- Updated dependencies [faa7050]
- Updated dependencies [acec0bd]
- Updated dependencies [301dab3]
- Updated dependencies [3c2774e]
- Updated dependencies [dd81bed]
- Updated dependencies [c4af6cc]
- Updated dependencies [a942076]
- Updated dependencies [46efd84]
- Updated dependencies [9520af9]
- Updated dependencies [9e9316c]
- Updated dependencies [5bfc3f2]
- Updated dependencies [66d32d5]
- Updated dependencies [16e3776]
- Updated dependencies [16e3776]
- Updated dependencies [da1a05b]
- Updated dependencies [abc777e]
- Updated dependencies [ad23b9c]
  - @listen-fire/module-kit@0.13.0

## 0.12.7

### Patch Changes

- 7cd7476: Each poll event is labelled with its kind, `eventType` `funding_round` (adapter protocol 2.3). Its stated protocol minor is unchanged: an older host routes a labelled event correctly.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
