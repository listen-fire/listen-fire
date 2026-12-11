# @listen-fire/module-runtime

## 0.12.9

### Patch Changes

- 64622d5: `secrets/oauth2` exports `CLIENT_ID_FIELD` and `CLIENT_SECRET_FIELD`, the credential fields `clientFromFields` reads the app from, so a host can name them.
- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- ab76c34: `Queue` keeps its events (`enqueue`, `complete`, `error`, `empty`) through an emitter of its own rather than Node's `EventEmitter`, so a module built as a WebAssembly component can use it. An `error` with no listener is no longer thrown. Accepts Node 24.
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.

## 0.12.8

### Patch Changes

- 26d988a: An Airtable listen can fire on one field changing, and on it changing to a value: `listen to hiring { base: "app…", table: "tbl…", field: "Stage", becomes: "Interview" } fire …` runs only when a change touched `Stage` and made it `Interview` (it was not `Interview` before). The `Record Change` event names the fields a change touched (`Changed Fields`) and reaches the row as it was through an `Old Record` edge, typed like the table, so `change-[:`Old Record`]->.Stage` is the `Stage` enum. A new Airtable webhook asks for previous cell values; select cells in a delivery read as their choice's name. The engine's listen scope gate (`eventMatchesTriggerScope`) applies `field` over an event's `changedFields` and `becomes` over its payload's `fields` and `previous`.
  
  The checker holds both keys against the table the listen watches. A module declares them with two new listen config formats: `field` (one field of the watched record) and `field-value` (a value of the field the `field` key names, beside exactly one `field` key). A `field` the table lacks is refused, naming the table's fields (`MOV_LISTEN_BAD_CONFIG`); a `becomes` that is not a choice of a select field is refused with a did-you-mean (`MOV_ENUM_UNKNOWN_VALUE`), and one of the wrong type for any other field (text for a number field) is refused (`MOV_LISTEN_BAD_CONFIG`), as is a `becomes` without a `field`. Only configs that could never fire are refused. `lf` applies the same `field` and `becomes` gate as the engine.
  
  A listen config format a checker does not know no longer refuses the catalog. A newer module may declare a format an older core lacks; its key's value is then a plain, unchecked value, and the checker says so once as an Info naming the format (`MOV_LISTEN_BAD_CONFIG`, severity info). `lf`'s manifest reader and the wire schema (`WireListenDeclarations`) keep such a format rather than refusing the manifest. So a module release no longer needs the core released first.
  
  `lf serve` registers Airtable webhooks. A module may declare `subscriptionScopeKeys` in its manifest (`module-kit` states them; Airtable's are `base` and `table`): `lf` then keeps one webhook per credential and scope, the scope being a listen's config values of those keys, and sends it as `scope` on `ensureEventSubscription` and `removeEventSubscription`, as the platform does. Each scoped webhook has its own door, `/api/public/webhook-sync/<provider>/<credential>/<key>` (the key is the scope's values, `appHIRE01.tblCAND01`), its own secret and pull cursor, and is kept in the credential's `webhook_subscriptions` field. A delivery there runs only the listens of that credential and scope; adding or removing a listen on another table registers or removes only that table's webhook. A module that declares no scope keys keeps its one webhook per credential, in the same fields and at the same door as before. A delivery's events are read (`preprocessInbound`, `wakeKeys`) as the user credential its door names, so a pulled source such as Airtable can read its payload feed. The fake Airtable gains a delivery door (`POST /airtable/control/deliver`) that queues a change on every webhook of the base that takes it and pings each one signed as Airtable signs, and its changes may carry previous cell values.
  
  Under `lf`, the event's `Record` and `Old Record` edges are narrowed to the table a movement's signature names, as the platform narrows them: in `function f(change: <hiring-[:`Record Change` WHERE `table` == "tblCAND01"]->>)`, `change-[:`Old Record`]->.Stage` is the Candidates table's `Stage` enum. A listen config key may declare `narrows: { collection, matchField }` (on the wire manifest; `module-kit` states it; Airtable's `base` and `table` do): it is one hop of the address. `lf` walks the address with the module's `edgesFrom` from the connection's root (a connection's entry position consumes the hops it pins), grafts a copy of the event node per address with its edges onto the last hop's collection retargeted at the walked table, and publishes the hop values a listen may name, so a listen's unknown table id is refused with a did-you-mean.
  
  Adapter protocol 2.4: an event subscription a source lets lapse. `ensureEventSubscription` may answer `expiresAt`, and a module may list `refreshEventSubscription` (`{ externalId, scope? }` → `{ expiresAt? }`); `PROTOCOL_MINOR` is 4 in `engine-contracts` and `module-wire` (`lf` and the engine speak 2.0 to 2.4). A module's stated minor is now what it needs its host to speak: its author's declared `protocolMinor`, else 0 — `protocolMinorOf`/`protocol_minor_of`, the module-kit stamping (TypeScript and Rust) and the slot manifests no longer raise it for offered methods, so a module listing `refreshEventSubscription`, a `.watch` or `work.enqueueIfAbsent` states 0 and an older host still reads it; `minorIntroducing`/`minor_introducing` name the minor that introduced a method a host requires. `lf` keeps each webhook's expiry with its registration and queues a `refresh_subscription` work row a day before it (halfway there for a lifetime under two days), which `lf serve` runs on its tick and `lf drain` takes, the wake slot told when it is due. A refresh that fails is printed once and tried again in 15 minutes; a webhook found lapsed is removed, registered anew and its pull cursor reset; one kept with no expiry is refreshed at once to learn it. Airtable answers its webhook's `expirationTime` as `expiresAt` from registering and refreshing, and lists `refreshEventSubscription`. The fake Airtable gains a clock (`POST /airtable/control/advance-clock { ms }`): a webhook past its expiry is pinged no more and cannot be refreshed. A webhook `lf serve` replaces because its events or door changed has its pull cursor reset too.

## 0.12.7

### Patch Changes

- 216a7a4: A module served by `serve-module` keeps a run's read memo and call ceiling, as it does in process. Each call is answered inside the run scope its `cacheScopeId` names: the calls of one run share it, two runs never do, and a call under `<none>` or `<slot>` (a host's own reads, a slot's calls) is answered outside any run.
  
  - The protocol has no message that says a run has ended. A scope is let go after 10 minutes with no call, or when the process keeps 64 and another run arrives (the least recently used goes).
  - The run scope (the read memo and the call ceiling) moved from the engine to `@listen-fire/module-runtime`, which the kit and the engine both stand on. The engine's segment opens it around every in-process adapter call as before; its exports are unchanged.
  - Under `lf`, the Affinity module's `AFFINITY_MAX_CALLS_PER_RUN` now counts, per adapter instance per run segment, as it does in process.
  - `serve-module` says so on stderr, once at start, when the process holds more than one copy of `module-runtime`'s run scope: a module on a different copy than the kit's would silently have no run cache or call ceiling.

## 0.12.6

### Patch Changes

- A served module's manifest states the adapter protocol minor it uses (`protocolMinor`), computed from the features the manifest uses. Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
