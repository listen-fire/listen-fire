# @listen-fire/evertrace

## 0.15.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.15.0

### Minor Changes

- d63c0eb: How a rate limited request is waited out is now two settings, with today's numbers as the defaults: `retry_budget_seconds` (60, the most all the waiting on one request adds up to) and `rate_limit_wait_seconds` (2, the wait when Evertrace names none). A request that gives up now says the setting that raises the budget. Give them at connect with `--setting`.

### Patch Changes

- bbf9d4a: A listen on `List Entries` no longer loses entries when a list gets more than 2,000 new ones between two looks, when entries are removed from a list while it waits to be read, or when a list is missing from one answer of Evertrace's list of lists. Before, it read the 2,000 newest, moved its mark past them, and the older new entries never arrived. Now each list keeps its own place. A list with more new entries than one look reads is read oldest first, as far as the new setting `list_pages` allows (20 pages of 100 entries by default), and the next look carries on from that place. A look that fails part way keeps every place where it was.
  
  A look that cannot deliver any of a list's waiting entries now fails and names the list and `list_pages`. More than 1,000 entries added to one list in the same millisecond do not stop the look: the place keeps the newest 1,000 of their ids and the module's log gets a line naming the list and the time.
  
  When Evertrace refuses one list (a 403 after access was removed), the look still delivers the other lists, the refused list keeps its place, and the module's log gets an error line naming the list at every look while the refusal lasts.
  
  The look loses no entry provided Evertrace returns entries that share a timestamp in the same order on every request. This has not been tried against Evertrace. It asks for pages of 100 entries only.
  
  An entry arrives once, except in these cases, where it arrives a second time: when more than 1,000 entries were added in one millisecond and its id was dropped from the place; on the first look after this upgrade, an entry made in the same millisecond as the last one delivered before it; when Evertrace answers that a list is not found and the list later comes back, every entry added to it since the listen went live; and after going back to an earlier version, every entry since the listen went live.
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
- dde1d33: A walk from a system's root whose filter listen-fire applies itself reads the whole collection on every run. The check warns on one (`MOV_HOP_FILTER_ENGINE`) where the module says the collection holds 10,000 records or more, or does not say how many, for every module, including one that declares no abilities. A module says it with `expectedRecords` on the collection's entry point, and a rough order of magnitude is enough; the catalog snapshot carries it on the collection and stays at contract version 3. Slack states about 1,000 channels and 1,000 users, so a walk over either is not warned. Affinity states 100,000 organizations and 100,000 persons, so a walk over either is. Affinity's opportunities, reminders and list entries, and Airtable's bases and tables, are stated small; an Airtable table's rows state no size. The handbook's traversal chapter says when the check warns.
- 2b342c2: listen-fire now runs Evertrace inside itself as a WebAssembly module, so a project that connects `@lf/evertrace` no longer needs Node to run it. Your programs read, write and listen to Evertrace as before, with these changes:
  
  - A read that fails with a server error, a lost connection or "too many requests" is now asked again, up to four tries in all. A write is asked again only when Evertrace refused it as too many requests or the connection was never made; any other failure of a write stops it and says it may have been applied.
  - After "too many requests", the wait is the number of seconds Evertrace states, in the `Retry-After` header or in the answer's `retryAfter`, and 2 seconds when it states none.
  - All the waiting on one request adds up to at most 60 seconds. If Evertrace asks for a wait that does not fit in what is left, the call now fails at once instead of waiting.
  - A refused API key now names the `@lf/evertrace` credential to check.
  - A program that creates a signal is now refused when it is checked, where before it passed the check and failed when it ran. Evertrace finds signals itself, so nothing ever created one. A program can still change `Screened` or `Viewed` on a signal it holds.
  - A write that Evertrace answers with a 408 (the request timed out) no longer says it was not applied, since Evertrace may have applied it.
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
