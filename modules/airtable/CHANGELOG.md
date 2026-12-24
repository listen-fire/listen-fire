# @listen-fire/airtable

## 0.16.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.16.0

### Minor Changes

- dcdc56f: Six numbers of the Airtable module are now settings, with today's number as the default: `webhook_pages` (1000 pages of a webhook's changes a ping reads), `retry_attempts` (5) and `retry_budget_seconds` (45) for how a failed request is tried again, and `schema_cache_seconds` (600), `schema_reread_seconds` (60) and `schema_evidence_reread_seconds` (30) for how long base and table names are kept. A value outside its range fails by the setting's name. Give them at connect with `--setting`.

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
- dde1d33: A walk from a system's root whose filter listen-fire applies itself reads the whole collection on every run. The check warns on one (`MOV_HOP_FILTER_ENGINE`) where the module says the collection holds 10,000 records or more, or does not say how many, for every module, including one that declares no abilities. A module says it with `expectedRecords` on the collection's entry point, and a rough order of magnitude is enough; the catalog snapshot carries it on the collection and stays at contract version 3. Slack states about 1,000 channels and 1,000 users, so a walk over either is not warned. Affinity states 100,000 organizations and 100,000 persons, so a walk over either is. Affinity's opportunities, reminders and list entries, and Airtable's bases and tables, are stated small; an Airtable table's rows state no size. The handbook's traversal chapter says when the check warns.
- 5f367c4: A record comes with the fields the program reads. The request for a step's records (`getRelated`, `iterateRelatedPage`) may carry `fields`, and each record answered may carry their values in `fields`; the engine reads a value that came with a record and calls `getFieldValue` only for one that did not. The kit's `relatedWithFields` builds such a record. Airtable sends every named field; Slack sends the fields it holds and leaves out the three that ask Slack. Within adapter protocol version 2, additive: a module that ignores the member works as before.
- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.15.1

### Patch Changes

- 9c6145f: A write of a select option the field lacks is refused as `UnknownOption { Field, Option }`, a refusal each table's record type declares, so a program may handle it with `else (why) { … }`. The handbook section shows it. The core floor is 0.17.1: its catalog holds `refusals`, which a 0.17.0 core refuses, and its section shows `else (why)`.

## 0.15.0

### Minor Changes

- ab76c34: Airtable ships as a WebAssembly component too: the package carries `dist/airtable.wasm` and declares it, with the one host it reaches, in its `lf` block (`component`, `reaches: ["api.airtable.com"]`). `listen-fire connect` installs it as that component, and an embedder's Node loads the same file. It needs this release of `@listen-fire/module-kit`, whose `adapter_protocol` it imports. Accepts Node 24.

### Patch Changes

- d27b247: A list field made after the module last read a table's fields (a new multiple select, link or attachment field) arrives as an empty list, not absent, on a row that holds any cell the kept fields cannot name, on a row of a table they lack, and on a delivery whose cells name a field they lack: the module reads the base's tables again first. A program checked in 0.17 cannot test a list field for absence, so it relied on this. A new list field that is empty on every row answered leaves no trace, and stays absent until the kept fields are read again (at most ten minutes later; a minute for a delivery).
- b31f04c: When Airtable answers a create, an update or a delete with a server error, the run says the write may have been applied, and `listen-fire runs rerun` refuses it unless you add `--force`. Run as a WebAssembly component, the run used to fail with `not an object` and did not say whether the record was made; run from Node it already said so. Airtable has no way to make a repeated write safe, so the write is not sent again. A write Airtable turned down (a 4xx such as 422), or one the host refused to send, now says it was not applied, so a rerun is allowed. A write Airtable took but whose answer could not be read says it may have been applied. The fault was in module-kit's shared retry helper: when it read a failed answer in a module built as a WebAssembly component, it failed with a type error. Every module built that way that uses the helper now says the true outcome too.
- e228da3: **Behaviour changed (patch, by the owner's decision):** `retryingFetch` no longer sends a write again after a server error or a lost connection by default. This holds for every write: creates, updates and deletes. It resends a write only when the vendor answered "slow down" (429), when the connection was never made, or when the request carries the module's declared repeat header. Otherwise it stops with `WriteMayHaveAppliedError`, which keeps the vendor's answer in its message and its status as a field. A passing 503 on a write used to be sent again; it now fails the run, saying the write may have been applied. Why: resending a write after a server error could apply it twice. A module that passes its own `mayRetry` is unchanged.
  
  A write whose retries are spent says "not applied" only if no attempt could have reached the vendor.
  
  - GitHub: the same resend decisions as before. The error's code and text change.
  - Attio: a server error or a lost connection stops a write at once. Queries sent as POST are still sent again. A create or update that fails after its first request was applied says the write may have been applied.
  - Airtable: as Attio. Its write errors name Airtable again.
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

- 5bc85fb: Needs the listen-fire 0.15 engine: release this only with listen-fire 0.15.0. A field Airtable can leave empty is typed as maybe absent (`mayBeAbsent` on its descriptor): text of every kind, a number, a date, a single select, a collaborator, a barcode, a formula, a rollup, AI text, the last-modified time and author. A checkbox Airtable leaves out of a row is read as `false`, and a list field (multiple selects, collaborators, attachments, lookups, linked rows) as `[]`, wherever a row is read: a table's rows, linked rows, a change's `Record`, `Current` and `Previous`. An autonumber, a count, the created time and the creator stay always present. The handbook section says so. Under a 0.14 engine this would refuse programs that checked before, which is why it ships with the 0.15 compatibility key.

### Patch Changes

- aa776ae: A base's description says in its first sentence that each of its tables is an edge named after the table, which rows are read and written along: off a connection made at the base (`connect … { base: "CRM" }`, then `c-[:Companies]->`) or off the base narrowed by name (`b-[:Companies]->`). The first sentence is what `listen-fire catalog` prints for a record type; the description used to say this in its second sentence, with the retired `base:` construction spelling.

## 0.13.3

### Patch Changes

- 216e7f8: An Airtable change carries its base and table (`parents`, each a `Base` or `Table` with `Id` and `Name`), read from Airtable's meta API at the door and kept a minute per base (a rename is carried within a minute, with no schema webhook), and a table's `Changes` declares them (`carries`: its base and table walked to from the workspace, its table alone on a connection positioned at a base). A host that lists no members judges a listen narrowed by base or table from the change alone. The embedded host accepts such a listen: it refuses only an earlier hop whose record the listen's last edge does not carry. Its peer floors on `@listen-fire/engine` and `@listen-fire/movement-lang` rise to `>=0.14.2`, the core whose judge reads that record: an older judge skips the hop and would fire under every table.

## 0.13.2

### Patch Changes

- 134ef2f: The core peer floor is now `>=0.13.0`. The handbook section's text is written for the 0.13 catalog, which a 0.12 core cannot read, so the range admitted a core its examples cannot be checked against.

## 0.13.1

### Patch Changes

- cb9b91a: A table's change names what 0.12's `Record Change` did again: `Changed Fields`, the fields the edit touched (every field a created row was given, none for a deleted one), and `Base Id`, `Table Id` and `Record Id`, Airtable's ids for the row's base, table and row (a deleted row's too, which `Record`, a read, cannot reach). Since 0.13 they were not on the change.
- c9eb661: A `unique by` write along a base's table edge (`write base-[:Companies]-> { unique by (Name) … }`, the base reached by `-[b:Bases WHERE b.Name == "…"]->`) updates the row it finds instead of failing with "cannot attach an existing Companies to Base". A row is in its base by being in one of the base's tables, so the update reports it attached already; a write off another base still fails by name.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.13.0

### Minor Changes

- c57641a: Airtable is listened to on a table's `Changes`, walked to by name (`listen to at-[b:Bases WHERE b.Name == "Finance"]->-[t:Tables WHERE t.Name == "Expenses"]->-[c:Changes WHERE c.Kind == "created"]-> fire review`). A change is one per row an edit touched (`Kind`, and the row before and after as `Previous` and `Current`, read through with `.` once tested present (`exists(c.Current) AND c.Current.Stage == …`; a created row has no `Previous`) and typed by the table's fields when the listen narrows to one table: `Candidates Change`), and its `Record` is the row as it is now, read from Airtable. One data webhook per base a listen's tables are in, over all its tables however many the listen watches (`Changes` declares `scopedBy: "Bases"`; at a connection positioned at its base it is delivered to the connection), and one schema webhook (`tableMetadata`) per base whose tables a listen narrows: 2 per base, the most Airtable lets one OAuth integration make, which the fake Airtable now enforces (a third live webhook on a base is refused); `Tables` declares `membersChange: "pushed"`, so a table renamed into the WHERE is watched from the rename. `Bases` is cheap to list and listed again hourly. A run can wait on a table's next change (`awaitKeys`). Adapter protocol 2.6. The root's `Base` collection is now `Bases`; `Record Change`, `listenConfig`, `subscribableEvents`, `subscriptionScopeKeys` and `listEventTypes` are gone, and a 0.12 settings listen is rewritten by `listen-fire upgrade`, keeping its meaning (`field` as `c.Current.F != c.Previous.F`, with `becomes` as `c.Current.F == v AND c.Previous.F != v`; the parameter retyped to the table's changes). A cell an update empties is absent from `Current`. Every cell of `Current` and `Previous` is the value its field declares (a collaborator by its email, a select by its name, a lookup as its values), so a listen compares them by value; attachments stay as Airtable sends them, and a `field` naming one is rewritten without `safe`. A registration with no webhook held first deletes any webhook left at its door, as Airtable keeps a lapsed one 7 days; a host must give each tenant connection a door URL of its own, or one tenant's registration deletes another's webhooks. A base's `Tables` and the root's `Bases` are read from Airtable each time they are listed, so a listen listed again sees a rename at once. A base holding a table named `Base`, `Table`, `Change`, `Row` or `Tables`, or one named as another table's changes (`Candidates Change`), or a table with a link field named `Changes`, is refused where it is described, naming what to rename. The module has a handbook section. The fake Airtable models schema webhooks, renames a table (`POST /airtable/control/rename-table`) or a base (`/rename-base`), and makes a table (`/create-table`).

### Patch Changes

- c4af6cc: `Bases` and a base's `Tables` declare how a listen learns their members changed in one member: `Bases` `membersChange: { relistEverySeconds: 3600 }`, `Tables` `membersChange: "pushed"` (where they declared `cheapToList` with `relistEverySeconds` or `parentChanges`).
- 4c09d6a: Airtable refusing a credential fails the call at once, where before every failure was retried as if transient, for over two minutes, saying nothing (`listen-fire check` with a placeholder token hung). A 401 is refreshed once where the host can, then answered as `credential_refused`, naming what Airtable said. Any other status no retry can change (a 403, a 404, a 422) fails at once, naming the status. Only a 429, a 5xx or a network error is sent again, through module-kit's shared `retryingFetch`: at most 5 attempts within 45 s of waiting, a 429 waiting Airtable's documented 30 s penalty, and then a failure naming the status, the attempts and the wait.
  
  module-kit: `CredentialRefusedError`, thrown by a module served through the kit, answers the protocol's `credential_refused` (not retryable), on which the calling host refreshes the credential and retries the call once. `retryingFetch` takes `rateLimitWaitMs`, the wait before retrying a 429 that names no Retry-After.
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

- 26d988a: An Airtable listen can fire on one field changing, and on it changing to a value: `listen to hiring { base: "app…", table: "tbl…", field: "Stage", becomes: "Interview" } fire …` runs only when a change touched `Stage` and made it `Interview` (it was not `Interview` before). The `Record Change` event names the fields a change touched (`Changed Fields`) and reaches the row as it was through an `Old Record` edge, typed like the table, so `change-[:`Old Record`]->.Stage` is the `Stage` enum. A new Airtable webhook asks for previous cell values; select cells in a delivery read as their choice's name. The engine's listen scope gate (`eventMatchesTriggerScope`) applies `field` over an event's `changedFields` and `becomes` over its payload's `fields` and `previous`.
  
  The checker holds both keys against the table the listen watches. A module declares them with two new listen config formats: `field` (one field of the watched record) and `field-value` (a value of the field the `field` key names, beside exactly one `field` key). A `field` the table lacks is refused, naming the table's fields (`MOV_LISTEN_BAD_CONFIG`); a `becomes` that is not a choice of a select field is refused with a did-you-mean (`MOV_ENUM_UNKNOWN_VALUE`), and one of the wrong type for any other field (text for a number field) is refused (`MOV_LISTEN_BAD_CONFIG`), as is a `becomes` without a `field`. Only configs that could never fire are refused. `lf` applies the same `field` and `becomes` gate as the engine.
  
  A listen config format a checker does not know no longer refuses the catalog. A newer module may declare a format an older core lacks; its key's value is then a plain, unchecked value, and the checker says so once as an Info naming the format (`MOV_LISTEN_BAD_CONFIG`, severity info). `lf`'s manifest reader and the wire schema (`WireListenDeclarations`) keep such a format rather than refusing the manifest. So a module release no longer needs the core released first.
  
  `lf serve` registers Airtable webhooks. A module may declare `subscriptionScopeKeys` in its manifest (`module-kit` states them; Airtable's are `base` and `table`): `lf` then keeps one webhook per credential and scope, the scope being a listen's config values of those keys, and sends it as `scope` on `ensureEventSubscription` and `removeEventSubscription`, as the platform does. Each scoped webhook has its own door, `/api/public/webhook-sync/<provider>/<credential>/<key>` (the key is the scope's values, `appHIRE01.tblCAND01`), its own secret and pull cursor, and is kept in the credential's `webhook_subscriptions` field. A delivery there runs only the listens of that credential and scope; adding or removing a listen on another table registers or removes only that table's webhook. A module that declares no scope keys keeps its one webhook per credential, in the same fields and at the same door as before. A delivery's events are read (`preprocessInbound`, `wakeKeys`) as the user credential its door names, so a pulled source such as Airtable can read its payload feed. The fake Airtable gains a delivery door (`POST /airtable/control/deliver`) that queues a change on every webhook of the base that takes it and pings each one signed as Airtable signs, and its changes may carry previous cell values.
  
  Under `lf`, the event's `Record` and `Old Record` edges are narrowed to the table a movement's signature names, as the platform narrows them: in `function f(change: <hiring-[:`Record Change` WHERE `table` == "tblCAND01"]->>)`, `change-[:`Old Record`]->.Stage` is the Candidates table's `Stage` enum. A listen config key may declare `narrows: { collection, matchField }` (on the wire manifest; `module-kit` states it; Airtable's `base` and `table` do): it is one hop of the address. `lf` walks the address with the module's `edgesFrom` from the connection's root (a connection's entry position consumes the hops it pins), grafts a copy of the event node per address with its edges onto the last hop's collection retargeted at the walked table, and publishes the hop values a listen may name, so a listen's unknown table id is refused with a did-you-mean.
  
  Adapter protocol 2.4: an event subscription a source lets lapse. `ensureEventSubscription` may answer `expiresAt`, and a module may list `refreshEventSubscription` (`{ externalId, scope? }` → `{ expiresAt? }`); `PROTOCOL_MINOR` is 4 in `engine-contracts` and `module-wire` (`lf` and the engine speak 2.0 to 2.4). A module's stated minor is now what it needs its host to speak: its author's declared `protocolMinor`, else 0 — `protocolMinorOf`/`protocol_minor_of`, the module-kit stamping (TypeScript and Rust) and the slot manifests no longer raise it for offered methods, so a module listing `refreshEventSubscription`, a `.watch` or `work.enqueueIfAbsent` states 0 and an older host still reads it; `minorIntroducing`/`minor_introducing` name the minor that introduced a method a host requires. `lf` keeps each webhook's expiry with its registration and queues a `refresh_subscription` work row a day before it (halfway there for a lifetime under two days), which `lf serve` runs on its tick and `lf drain` takes, the wake slot told when it is due. A refresh that fails is printed once and tried again in 15 minutes; a webhook found lapsed is removed, registered anew and its pull cursor reset; one kept with no expiry is refreshed at once to learn it. Airtable answers its webhook's `expirationTime` as `expiresAt` from registering and refreshing, and lists `refreshEventSubscription`. The fake Airtable gains a clock (`POST /airtable/control/advance-clock { ms }`): a webhook past its expiry is pinged no more and cannot be refreshed. A webhook `lf serve` replaces because its events or door changed has its pull cursor reset too.
- 38cfb03: The listen description says a `field`/`becomes` listen's movement must name its table in the signature (`<hiring-[:`Record Change` WHERE `table` == "tbl…"]->>`), which `lf check` now requires: the event is narrowed only by the address the signature names. Additive to the field-change listen, new in this unreleased cycle.
- b242fce: An Airtable single or multiple select field now publishes the base's choices as an enum, so a program that writes or compares a value the base does not have is refused (`MOV_ENUM_UNKNOWN_VALUE`). A select with no choices listed stays text.
- d715ba3: An Airtable webhook asks for every field's current value (`includeCellValuesInFieldIds: "all"`) beside the previous ones, so a change event's `Record` is the whole row, not just the cells that changed; `Changed Fields` still names only those. `ensureEventSubscription` registers anew a held webhook whose specification asks for less (it lists the base's webhooks to read it). A table describes its rows' Airtable id as a read-only `Id` field, unless it has a field of that name. The fake Airtable lists a base's webhooks with their specifications and sends a change's other cells as `unchanged` when the webhook asked for them. Both additive to the field-change listen, new in this unreleased cycle.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
