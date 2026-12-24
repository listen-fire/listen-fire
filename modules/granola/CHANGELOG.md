# @listen-fire/granola

## 0.14.4

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.14.3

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
- a37cbdb: listen-fire now runs Granola inside itself as a WebAssembly module, so a project that connects `@lf/granola` no longer needs Node to run it. Your programs read and listen to Granola as before, with these changes:
  
  - A request that fails with a server error, a lost connection or "too many requests" is now asked again, up to four tries in all.
  - A "too many requests" answer no longer waits without limit. The wait is the number of seconds Granola states in `Retry-After`, and all the waiting on one request adds up to at most 20 seconds. If Granola asks for a wait that does not fit in what is left, the call now fails at once.
  - A refused API key now names the `@lf/granola` credential to check.
- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.14.1

### Patch Changes

- f03e5cb: A walk with a WHERE and a `LIMIT` no longer stops at the limit before the engine has tested the records. Granola applies no test of a walk's WHERE itself, so it now takes the `LIMIT` only when the walk has no WHERE; with one it returns every note and the engine keeps the first that pass. Before, `LIMIT 5` with a WHERE could answer fewer than five notes while more matched.
  
  A walk with a `LIMIT` also skipped empty notes after cutting to the limit, so it could answer fewer than asked. It now skips them first.
- f66f8bd: The catalog describes `Folders` with `List.includes(n.Folders, "deals")`, where it named the retired `CONTAINS`.
- e2c532a: The catalog's description of `Meetings` says that a walk with a `WHERE` reads every note since its date bound and the engine filters them, so a `LIMIT` does not shorten that read.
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

## 0.14.0

### Minor Changes

- Claims: `Note Owner Email` is a `claim:email/address` (lower case): the address is Granola's own answer to the connection's credential. The module no longer declares `getActorCandidates` or `extractActor`, and its arrivals carry no `actor`.
- Peer floors on `movement-lang`, `engine` and `engine-contracts` are raised to `>=0.16.0 <1.0.0`: the branded, nullable claim fields above are types a core before 0.16 cannot read.

## 0.13.2

### Patch Changes

- 74127fc: The actor each module names now says `proven: true`: the host admits a delivery only when the source system signed it (Slack, Telegram, Attio, WhatsApp), or the address is the source system's own answer to the connection's credential (Granola). Email states nothing, since nothing vouches for a `From` line.

## 0.13.1

### Patch Changes

- 4516899: Each module says who acted where it builds an arrival (adapter protocol 2.7 `actor`): who posted, reacted or pressed in Slack, a Granola meeting's owner, a mail's sender, a Telegram or WhatsApp sender, the Attio member who made a change. A run reads `@actor_*` from it; `extractActor` and `getActorCandidates` read it from the run's trigger (`event.arrival.actor`), Slack still resolving the member's email through `users.info` and email still adding its forwarding relays. `module-kit` gains `firedActor(event)`.
- 4bb86df: A run a Granola meeting fires reads the meeting's owner as its actor again (`@actor_email`, `@actor_name`): the module reads it from the meeting that arrived, where 0.13.0 read the 0.12 event's payload, which a 0.13 run is never handed, and answered no actor.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.13.0

### Minor Changes

- 1d7a03c: Granola meeting notes arrive on the connection's `Meetings` edge, readable and listenable, polled every five minutes (lf.yaml `pollEvery` overrides it for a connection): `listen to granola-[n:Meetings WHERE n.Folders CONTAINS "deals"]-> fire f`. Each note new or changed since the last poll arrives once, versioned by its `Updated At`, with `occurredAt`. A new field, `Folders`, lists the folders a note is in by name, lowercased, and takes `CONTAINS`; the module applies the taken filter itself. It declares how a 0.12 `listen to granola { folder: "Deals" }` becomes it (`listenSettingsBecome`, the folder lowercased as 0.12 compared it) and no longer declares `listenConfig`, a `fires` edge or event types. Adapter protocol 2.6.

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

- 7cd7476: Each poll event is labelled with its kind, `eventType` `note` (adapter protocol 2.3). Its stated protocol minor is unchanged: an older host routes a labelled event correctly.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
