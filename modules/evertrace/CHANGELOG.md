# @listen-fire/evertrace

## 0.14.1

### Patch Changes

- f03e5cb: A walk with a WHERE and a `LIMIT` stops at the limit only when Evertrace applied every test of the WHERE exactly (a `Score` lower bound from 1 to 10, or `Saved Search ==` on its own). A test Evertrace matches loosely (`Name ==` is a partial match, a date is sent as a whole day) now returns every loose match, and the engine keeps the first that pass. Before, `LIMIT 5` with such a test could answer fewer than five records while more matched.
- 8f838b7: `"YC Alumni" IN s.Tags` (a literal tested against a list field) is sent to Evertrace as the same filter `s.Tags == "YC Alumni"` sent, instead of fetching every signal and filtering them in the engine.
  
  A list entry whose signal or list Evertrace no longer has answers none along `Signal` or `List`, so the run fails with the engine's message naming the edge, which declares exactly one. Before, the 404 failed the run as a connection error that hid the cause. Any other failure still fails the run as before.
- a77b0ab: An edge that always holds one record says so (`neverEmpty: true` beside `cardinality: 'one'`): GitHub's repository of a notification, pull request or issue, Evertrace's signal and list of a list entry, Gmail's message of a labeling and Stripe's subject of a change event. A program reads each with the plain `.Field`, and `listen-fire` 0.17 fails the run if the module ever answers none.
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

- Hosts from 0.16 no longer ask a module who acted (adapter protocol 2.10); the module's context carries `host` and nothing else of its behaviour changes.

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

- 55ff68c: Evertrace arrives on two listenable edges, each polled every five minutes (lf.yaml `pollEvery` overrides it for a connection) with its own cursor: `Signals`, the edge past signals are read along (``listen to evertrace-[s:Signals WHERE s.`Saved Search` == "Stealth in Europe"]-> fire f``), and `List Entries`, which lands a `List Entry` each time a signal is added to a list (``listen to evertrace-[e:`List Entries` WHERE e.`List Name` == "Pipeline"]-> fire f``). An arrival carries `occurredAt`; an entry is `about` its signal. New fields: `Saved Search` on a signal (an owned `EvertraceSavedSearch`, a saved search by title or id; the module reads the search and judges the rest of the taken filter itself, and a walk of `Signals` reads through it too, each signal carrying the search it was found by) and `List Name` (an owned `EvertraceListName`, by name or id, choosing the lists read) and `List Id` on a list entry. A signal and a list entry each have an `Id`, its identity. It declares how a 0.12 `listen to evertrace { search }` and `{ events: ["list_entry"], list }` become these (`listenSettingsBecome`, chosen by the event named; one naming both events has no rewrite) and no longer declares `listenConfig`, `fires` edges or event types. Adapter protocol 2.6.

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

- 7cd7476: Each poll event is labelled with its kind, `eventType` `signal` or `list_entry` (adapter protocol 2.3). Its stated protocol minor is unchanged: an older host routes a labelled event correctly.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
