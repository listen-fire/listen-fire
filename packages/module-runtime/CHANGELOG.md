# @listen-fire/module-runtime

## 0.13.0

### Minor Changes

- b696de5: `LF_TOKEN_CALL_TIMEOUT_MS` (or `tokenSettings`) now takes any positive value in a Node host. It stopped the start by name at 25000 or more, because the secrets module client (`SecretsSlotBackend`) holds a lock lease of a fixed 30 seconds. The client now takes `{ leaseMs }`, and `SecretsSlotBackend.leaseFor(callTimeoutMs)` gives one a token call of that time limit ends well inside. An embedder that keeps secrets in a secrets module and sets a time limit of 25000 or more passes it.

### Patch Changes

- 9fd77df: A credential may be declared `jwtBearer` (adapter protocol 2.14, listen-fire 0.18.0): the manifest says, as data, which field holds the private key, the statement's claims, the token address and how its answer reads, and the host makes the token. The wire schema reads the declaration. The engine's remote host, module-kit's component host and `@listen-fire/embed` read the declaration under the same rules as listen-fire and refuse one that breaks them by name (`CREDENTIAL_DECLARATION_REFUSED`); each makes the token from the key, as listen-fire does, and hands the module the token and never the key.
- 285d77f: `googleServiceAccountCredential(scope)` in the module kit gives the declaration of a Google service account as data: the host signs with the account's private key, posts the statement to `https://oauth2.googleapis.com/token` and hands the module `access_token` and `expires_at`, never the key. A package that declares it lists `oauth2.googleapis.com` in `lf.reaches`. `JwtBearerCredentialDeclaration` is the type of any `jwtBearer` declaration.
  
  A private key left in any other field of any credential is now refused by name (`PRIVATE_KEY_IN_FIELD`) when a Node host hands the credential to a module, as listen-fire refuses it. An embedder that keeps a PEM in an ordinary credential field must move it into the key field of a `jwtBearer` credential, or stop keeping it in the credential. A `jwtBearer` declaration whose kept answer fields (`answer.keep`) name a token (`refresh_token`, `id_token`) is refused. The component host refuses a setting shaped like a private key for a module that declares a `jwtBearer` credential.
- 1e579b2: The kit builds a module that fills the models or the judge role as a WebAssembly component. A module declares `"lf": { "role": "models" }` (or `"judge"`) in its `package.json`; `lf-build-component` then builds it against that role's world, which exports `lf:module/models@0.1.0` (or judge) and imports what an adapter is lent: `fetch` and `log`. A models module declares no `lf.capabilities`; a judge may declare `models`, which builds it against the world that imports `lf:module/host-models@0.1.0`, and the kit's `componentModels` calls it. Its entry is `componentRole({ manifest, answer })` from `component/role_entry`, where `answer` is the same slot answer function a served slot module uses. Any other role named in `lf.role` fails the build and lists the roles the kit builds. `module-runtime` moves `answerSlotRequest`, `SlotAnswer` and `SlotRefusal` into a file free of Node (`module_wire/slot_answer`); `module-runtime/module-wire` exports them as before.
- c072086: The models slot's `models.call` carries more of a call, as optional fields inside adapter protocol 2. The request may carry `blocks` (`[{ text, cacheBreakpoint? }]`, beside `userMessage`, which may be left out when `blocks` is sent) and `maxContinuations`; listen-fire always sends `maxTokens`. The answer may carry `truncated`, `continuations` and `effortSteppedDown: { from, to }`. A module that sends or reads none of them is answered as before. The conformance suite gains a case that sends blocks.
  
  A sent `maxTokens` no longer means "do not continue": a models module continues a cut off reply up to `maxContinuations` times and answers `truncated: true` if it is still cut off. A models module written by others that ignores both returns a cut off reply that nothing flags.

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
