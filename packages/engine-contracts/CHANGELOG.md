# @listen-fire/engine-contracts

## 0.18.5

### Patch Changes

- The run input gains two optional fields, `traceHandOver` (`held` or `eachStatement`) and `maxHeldTraceEntries` (default 256), which say when the engine hands a run's trace to its host.

## 0.18.4

### Patch Changes

- Four programs that checked clean on 0.18.3 and failed at run or were refused later now run or are refused where written; six parse and check messages name the remedy. The release's CHANGELOG entry lists each.

## 0.18.3

No changes in this release.

## 0.18.2

### Patch Changes

- 070de1a: The engine's schema projection (what an embedder's `introspectAdapter` builds a catalog through) keys every type by its module's own id and shows its name beside it where the two differ, as `listen-fire` does: two types of one name in one connection are two types. `introspectAdapter` refuses a module that lists two different types under one id, in the tool's words (`oneTypePerId`, new in engine-contracts). A module whose ids are its names gets the catalog it had.
- f2f7345: The kit's name resolver (`BaseAdapter.resolveTypeRef`, and the resolver a module reaches through `this.resolver`) answers a type id with itself and a display name one entry holds with that entry, for the type, a field, an edge and a collection. A display name two entries hold, such as `Deals` shown by `tblA` and `tblB`, is refused naming both ids, in the `try…` variants too (it took the last). The contract's comments say `recordType` is the type id and that a tool before 0.18.2 or a module not yet released again still sends the display name.
- 74ace5b: Two tables a module gives one id, with different fields, are refused by name, naming both members, where the tool kept the first. A write's variant names its type by the name it shows or by its id; a name two types show builds no variant, with a note.

## 0.18.1

### Patch Changes

- e8e5aa0: An adapter call carries the run's budget (`budget`), as a priced call does, and a Node host may answer it a `budget` refusal, which parks the run at its cap.
- 770dc2d: A call made for a step of a run carries the run's `budget`. The kit puts it, less what the call's earlier asks cost, on each model ask. An ask the host refuses throws `ModelBudgetSpentError`, and a call that lets it escape answers `budget_spent` (a write that sent its vendor a request first answers `write_may_have_applied`).
- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.
- 8b9a278: A component that declares `models` is lent the embedder's `moduleHost.models` (`loadComponent`, `loadComponentBytes`, `loadInstalledModules(folder, { moduleHost })`), told which module asks, and refused at load by name without it. Each answer's cost rides the call's own answer. An ask whose budget is spent is refused in listen-fire's words without asking, and the embedder's models may answer that refusal themselves. `HostModels` and `ModuleHostLending` are exported from `@listen-fire/embed`; `BUDGET_SPENT_MESSAGE` and `HostModelPricedAnswerShape` from `@listen-fire/engine-contracts`.
- 66ae28f: `PROTOCOL_MINOR` is 15, adapter protocol 2.15, which names `warnings` on a write's answer. A host behaviour, so a module states no minor for it.
- 7d626df: A write's answer (`createRecord`, `updateRecord`, `deleteRecord`, `linkRecords`, `unlinkRecords`) may carry `warnings`, a list of text; a link or unlink answer keeps it. A `warnings` that is not a list of text never fails a write that landed: the wire lets it through and the engine traces one warning saying it could not be read.

## 0.18.0

### Minor Changes

- 9fd77df: A credential may be declared `jwtBearer` (adapter protocol 2.14, listen-fire 0.18.0): the manifest says, as data, which field holds the private key, the statement's claims, the token address and how its answer reads, and the host makes the token. The wire schema reads the declaration. The engine's remote host, module-kit's component host and `@listen-fire/embed` read the declaration under the same rules as listen-fire and refuse one that breaks them by name (`CREDENTIAL_DECLARATION_REFUSED`); each makes the token from the key, as listen-fire does, and hands the module the token and never the key.
- 36ff726: A declared limit may carry `burst` beside `calls` and `per`: how many calls may go at once, a whole number from 1 to 95% of `calls` less one. `burstRefusal` says why a `burst` is refused, and the manifest's `WireDeclaredLimit` refuses it. `limiter.acquire`'s `limits[]` carry `burst`.
  
  Every limiter keeps `calls` per `per` as a token bucket, not a rolling window: 95% of `calls` usable, a bucket of `burst` or a quarter of that, the rest refilled evenly. The engine's `MemoryLimiter` does (it takes `now` and `random` for tests), and `bucketOf`, `HEADROOM`, `BURST_SHARE` and `RETRY_SPREAD` are exported from `public/limiter`; `windowCost`, `inWindow`, `windowRetryAt` and `WindowCall` are removed. A refusal's `retryAt` gains up to a tenth of its wait at random. `limiterContractCases` changed with it: a limiter that passed the old cases fails the new ones.
- c072086: The models slot's `models.call` carries more of a call, as optional fields inside adapter protocol 2. The request may carry `blocks` (`[{ text, cacheBreakpoint? }]`, beside `userMessage`, which may be left out when `blocks` is sent) and `maxContinuations`; listen-fire always sends `maxTokens`. The answer may carry `truncated`, `continuations` and `effortSteppedDown: { from, to }`. A module that sends or reads none of them is answered as before. The conformance suite gains a case that sends blocks.
  
  A sent `maxTokens` no longer means "do not continue": a models module continues a cut off reply up to `maxContinuations` times and answers `truncated: true` if it is still cut off. A models module written by others that ignores both returns a cut off reply that nothing flags.
- 3a51c8b: A module may declare `lf.reachesAnyHost`, one sentence of 1 to 300 characters saying why it cannot name the hosts it reaches. The Node host then lets the module's requests, and the URLs it hands its host to fetch, go to any host over https on port 443. Plain http, other ports and redirects stay refused for a host the module does not name, and the address a name resolves to is not checked.
  
  - `@listen-fire/embed` reads `reachesAnyHost` from a lock's manifest by the rules listen-fire reads it by (any other value, `true`, `false`, `null` and `""` included, makes the lock unreadable), and `VerifiedModule` gains `reachesAnyHost: string | null`.
  - `@listen-fire/module-kit`: `ComponentLoading` gains `reachesAnyHost?: boolean`, `ReachableHosts` gains `anyHost`, and `componentImports` takes `reachesAnyHost`. A copy of a component loaded for named hosts never answers a load that asks for any host, or the reverse.
  - `@listen-fire/engine-contracts` ships `conformance/module-reach.json`, the cases both hosts decide a request by, and `module-lock.json` gains cases for `reachesAnyHost`.
- 39d63ea: A `resolveEntity` candidate may carry `exact` (adapter protocol 2.13, listen-fire 0.18.0). `true` says the module's own rule found this record, and `unique by (FUZZY …)` takes it without asking the judge when it is the only exact candidate, even beside near ones; `false` says it is never taken without the judge; a candidate with none is compared on the written fields as before. Two exact candidates go to the judge. A value that is not `true` or `false` fails the write by name. A module states no minor for it: an older host ignores the member and asks the judge.
- 585ff7e: A module that fills the limiter role may open connections. A module's manifest setting may declare `address: { defaultPort }`, which marks a setting whose value is a URL the module may connect to (`WireModuleSetting`). The kit's `module.wit` gains the `net` interface (`connect`, and a `connection` resource with `write`, `read` and `start-tls`), the `limiter` interface (`handle`) and the `limiter-component` world, which a Rust limiter module builds against. A package declares the capability with `"capabilities": ["connect"]` and the role with `"role": "limiter"`. The kit does not build a limiter from TypeScript.
- 86c3563: A run's limit counts requests to outside systems: `maxRunRequests` in `lf.yaml`, 10,000 by default, kept across the run's waits. A run that passes it fails with `RunRequestLimitExceeded` (the host's answer kind is `request_limit`). A request is counted where it is made: the requests a Node served module states in its answer's `requests`, or 1 when it states none; each web request of a WebAssembly module, whether or not it declares `hostLimits`; the host's read of a file link; a token refresh the host sends; a `fire`'s file fetches. Calls to a model, the judge and text from scans are priced by the run's cost limit and are not counted. The embed host and the fragment API have no request limit. A value in `lf.yaml` that cannot be read stops `listen-fire` when it starts, naming the setting.
  
  The module kit states `requests` on every answer: the web requests the call sent through `ctx.fetch`, retries included, and not the requests to the host's own address. `PROTOCOL_MINOR` is 12 (adapter protocol 2.12, a host behaviour: a module states no minor for it); an older host ignores `requests`, and a host refusing a newer module says it speaks 2.0–2.12.
  
  ### Breaking
  
  - From 0.18.0 a run's limit counts requests to outside systems, not calls to modules. Why: the limit of 2,000 calls to modules stood in for three different costs and stopped an ordinary program, one that read three fields of each deal failed at 334 deals. What to change: nothing, for a program that stopped at 2,000 calls; set `maxRunRequests` in `lf.yaml` to use another number.
  - `REMOTE_ADAPTER_MAX_CALLS_PER_RUN` is retired. A host that sets it refuses every run, naming it. Unset the variable, and write `maxRunRequests` in `lf.yaml` if you need another number.
  - The failure `AdapterCallCeilingExceeded` is now `RunRequestLimitExceeded`: it is another limit, not a new text for the old one. Change anything that looks for the old name. The Rust host answers the kind `request_limit` where it answered `call_ceiling`; only the TypeScript host still answers `call_ceiling`.
  - A run's count is kept in the store, so a store module must answer `runs.requests` and `runs.addRequests` (a separate entry below).
- 86c3563: A module that stops a walk at a ceiling of its own can say so. The last page of `iterateRelatedPage` may carry `more: true`, and an edge may declare a `ceiling`, the most records one walk answers (adapter protocol 2.12). A walk a module cut fails with `MOVENG_WALK_CUT` unless its `LIMIT` was reached and the module sorts in the walk's order; one the engine sorts fails, with a sentence added to the text. The same holds for a walk inside an expression and for an `EXISTS` over a module that streams: they now read through the paged call. A module that offers only `getRelated` cannot say it cut, and its walks are not checked.
  
  `listen-fire check` warns of a hop over an edge that declares a `ceiling` with no `LIMIT` within it, or with an `ORDER BY` the module does not apply (`MOV_WALK_CEILING`): "Every run reads at most N records of 'X', the module's own ceiling; with no LIMIT the run fails when there are more." The module applies a walk's order when the `ORDER BY` is the edge's declared natural order, its field and direction, whatever the field's type.
  
  A walk's kept records are one count for the walk statement, across its start records and hops, against `MOVEMENT_MAX_COLLECTION_ITEMS` (1,000,000 by default). The walk fails while it fetches, naming the walk, and not after every record is held.
  
  ### Breaking
  
  - From 0.18.0 a walk a module cut at its own ceiling fails with `MOVENG_WALK_CUT` where it used to end short without a word. Why: a program that read the first records of a list as if they were the whole list gave a wrong answer and no sign of it. What to change: add a `LIMIT` with an `ORDER BY` the module applies, narrow the `WHERE`, or raise the module's ceiling setting (Gmail's `search_ceiling`).
  - From 0.18.0 a walk inside an expression, and an `EXISTS`, over a module that streams reads through the paged call, so a cut list fails them too. An `EXISTS` stops at the first record that holds and is then true; over a cut list it fails only when no record it read holds: narrow the `WHERE`.
  - From 0.18.0 a walk that keeps more than `MOVEMENT_MAX_COLLECTION_ITEMS` records fails while it fetches. What to change: nothing, unless a walk held over a million records; then narrow it.
- 71687b0: The embed reader reads `lf.lock` formats 1 and 2, and a module's written name, `role=@scope/name`, as a lock key and as a folder under `lf-modules/`. A manifest may hold `role`. A key under `@builtin/` is refused, and a format 1 lock with a role key is refused. `loadInstalledModules` refuses to start a module that fills a role (`MODULE_ROLE_NOT_SUPPORTED`), since this release has no contract for one. `MODULE_LOCK_VERSION` is 2, and the `module-lock` contract supports formats 1 and 2. A reader of an earlier release refuses a format 2 lock with `LOCK_FORMAT_UNKNOWN`.
- 0.18.0, a new compatibility key. Its breaks: the download carries no adapter module and no plugin but `web`, so each is installed with `listen-fire add`; `@lf/forms` is removed; `@lf/email` is split into `@lf/resend` and `@lf/mailgun`; `@lf/google-sheets` is part of `@lf/google-drive`; the Telegram module has no linked identities; listen-fire builds no model client in, and the Anthropic client is the module `models=@lf/anthropic`; the Node judge, the Node Postgres limiter and four Node modules leave the release, and a project adds the module that replaces each; WhatsApp is reached through Meta only; a module that fills a role is written `role=@scope/name`, and the parts built into listen-fire are named for the role they fill (`store=@builtin/postgres`, and an old name is refused with its new one, `BUILTIN_NAME_RETIRED`); the Slack module's environment variables are settings; `@lf/system` is the unit `system`; the Affinity module asks no model and its `Full name` is read only; every Postgres address requires TLS unless it says `sslmode=disable`; the limiter slot's wire carries lengths of time, a `limiter.acquire` needs `holdMs`, and a declared rate is a token bucket; a run's limit counts requests to outside systems; a module's answer is refused above `maxAnswerBytes`; a walk a module cut at its own ceiling fails; a private key in an ordinary credential field is refused; a `fire` stores the files it passes, a file read that cannot get the bytes fails the step, and a stored file nothing mentions is deleted; a credential field named `baseUrl` no longer lends its address by that name; a WebAssembly module a Node host runs has 300 seconds for each call; the lock reader in `@listen-fire/embed` refuses `capabilities` it does not know; the modules read a list to its end or fail, and a write that may have been made is not sent again. A pin of `0.17.x` is refused by name, and `listen-fire upgrade` moves it once every file checks clean. The wasm artifacts are rebuilt. The guide is `docs/language/migrating-to-0.18.md`.

### Patch Changes

- 6b52705: Fixes to how the Node host lends a credential's address.
  
  - A request to an IPv6 address written in a long form (`http://[0:0:0:0:0:0:0:1]:9/`, `https://[2001:0db8::1]/`) is answered to the module. It was sent and then refused as a followed redirect, with a message that named the embedding program's `ctx.fetch`.
  - A module that names an address field (`lf.addressField`) and declares a `jwtBearer` credential is refused when it loads, with the text listen-fire's command line tool gives, since the host would send the token it makes to an address a customer typed.
  - A request whose URL holds a user name or password is refused before the platform's `fetch` is called, naming the origin only. That `fetch` rejects such a URL with a message that repeats it.
  - A file the module hands its host that the credential's address does not lend says so in the call's log, with the origin only.
  - `connect` refuses a credential with two fields that differ only in letter case and both match the address field. A lock whose manifest fills a role and names an address field is refused, as listen-fire refuses it.
  - The error for a file the host could not read (a refused or failed fetch of a module's file) names the file's origin only: its path and query are left out, since a signed link's query can be a key.
  - A TypeScript adapter's `readHandedFile` refuses a file URL that holds a user name or password before fetching it, naming the origin only.
  - A request that names a call that is not running is refused with "the call it names is not running".
  - `engine-contracts`: `conformance/module-reach-node.json` holds the cases only Node's default of `lendAnyAddress: false` answers, and `conformance/module-reach.json` gains two long form IPv6 cases.
- 15e4f77: A module whose package names the credential field that holds its server's address (`lf.addressField`) is lent that address's scheme, host and port in the calls made with that credential, and in no other call. Before, one customer's `baseUrl` let every later call of every customer reach that host on any port. On a Node host a customer's address is lent over https on port 443 unless the embedding program sets `lendAnyAddress`, since a credential's fields are the customer's. listen-fire does not check whether an address is on a private network.
  
  What breaks for an embedding program:
  
  - A credential field named `baseUrl` no longer lends anything by its name. Pass the package's `lf.addressField` as `addressField` to `loadComponentModule` or `loadComponentBytes`. `loadInstalledModules` reads it from `lf.lock`.
  - A customer's address over plain http, or on a port other than 443, needs `lendAnyAddress: true` (`loadComponentModule(path, { addressField, lendAnyAddress: true })`, `loadInstalledModules(folder, { lendAnyAddress: true })`). Without it, `connect` refuses the address and names it, and a request to it is refused with the reason in the call's log.
  - An address with a user name or password in it is refused at `connect`, and lends nothing to a call.
  - `@listen-fire/module-kit`: `InstanceCalls.userHosts` and `hostsOfBaseUrl` are gone. Each running call's entry carries the origins lent to it. `ReachableHosts.user` is now `origins`, a list of origins. `mayReach` takes an origin, `fetchAsModule` takes the URL as written, and `refusedUpdateFields` takes the address field, which a module may not update. `LoadedComponent.fetch` takes `{ url, credentialAddress }`. The loaded module definition carries `addressField` and `lendAnyAddress`. `urlAsTheHostReadsIt` moved to `module-kit/lent_address`, with `originOf` and `lentAddress`.
  - `@listen-fire/embed`: `VerifiedModule` gains `addressField: string | null`. A lock whose manifest names a field the host reads as its own, or no field name, is refused by name.
  - `@listen-fire/engine-contracts`: a case of `conformance/module-reach.json` may say `lendAnyAddress`, the host setting its verdict assumes.
- 4f0cd51: A Node program runs a WebAssembly module that keeps state. `@listen-fire/module-kit` lends each call a handle to the state of the credential the call carries, with the same limits and refusal texts as `listen-fire`. A host built on the kit gives `loadComponentModule` and `loadComponentBytes` `declared: { package, capabilities }`, runs each call inside `inCallOrigin(...)`, and supplies a store with the five calls `get`, `entries`, `write`, `deleteState` and `deleteModule`, each naming the tenant. The store does the counting: its `write` checks one change against the limits and makes it in one step, and answers written, changed, or refused by the state, the module or the tenant. The kit keeps no counts. `limitedModuleState(store)` wraps the store with what a module may send, and its `deleteState` and `deleteModuleState` delete one credential's state under every module or every state kept for a module. `memoryModuleState()` is a store to test with, `postgresModuleState({ connect, schema })` keeps state in Postgres in tables it makes on its first call (the kit has no Postgres driver: pass `connect: () => pool.connect()`, lend a connection no other caller uses until it is released, and set a `statement_timeout` on the pool; it was tested on Postgres 16), and `checkModuleStateStore({ open })` drives a store of your own through every rule and answers `{ found, notChecked }`: what it got wrong, and what it could not check, as the bound on a call when the store has no `boundsCalls()`. With a store that passes it, a state's limits are exact across processes, and a module's and a tenant's totals may each be passed by one value for each write in flight. A write and each delete are handed `ended`, which answers whether the call has ended, and a store sends nothing once it answers true. When a store call throws, the module is answered `the module state store failed` and the error goes to the log given at load. A key that holds U+0000 or a lone surrogate is refused. The Postgres store answers a lock or statement timeout, a serialisation failure or a deadlock as `the module state store was busy and changed nothing; try again`.
  
  `@listen-fire/embed` supplies all of it. `createEmbeddedHost({ moduleState })` takes the store, and keeps state in memory without one. Every `connect` with a credential gives the connection a state id, the field `lf_state_id` of the stored credential. Connecting a static credential again over a live connection of the same module keeps its id and values. Any other `connect`, including every OAuth sign in, makes a new id and deletes the old values; `disconnect` deletes them too. Old values are deleted under every module of the tenant, a module no longer registered too. When deleting fails, the error names the old state id, and the new connection stands. A connection made by an earlier release gets its id the first time a module that keeps state is loaded on it, with no reconnect. A vault shared by several processes needs a `writeBack` that honours the record's version. `connect` refuses a credential that names `lf_state_id`, in any letter case. `moduleHost` can no longer supply a state store. Values are not encrypted, so keep tokens in the credential.
  
  Every component a Node host runs now has a time limit of 300 seconds on one call, set with `callDeadlineMs` when loading it. Before, there was none. A call that runs past it fails with `module "{name}" did not answer "{method}" within {seconds}s`.
  
  The lock reader in `@listen-fire/embed` refuses a component manifest whose `capabilities` is not a list of `state` or `connect`, as `listen-fire` does. `@listen-fire/engine-contracts` adds the shared lock cases that carry them.
- Updated dependencies [39d63ea]
- Updated dependencies [86c3563]
  - @listen-fire/movement-lang@0.18.0
- dde1d33: A walk from a system's root whose filter listen-fire applies itself reads the whole collection on every run. The check warns on one (`MOV_HOP_FILTER_ENGINE`) where the module says the collection holds 10,000 records or more, or does not say how many, for every module, including one that declares no abilities. A module says it with `expectedRecords` on the collection's entry point, and a rough order of magnitude is enough; the catalog snapshot carries it on the collection and stays at contract version 3. Slack states about 1,000 channels and 1,000 users, so a walk over either is not warned. Affinity states 100,000 organizations and 100,000 persons, so a walk over either is. Affinity's opportunities, reminders and list entries, and Airtable's bases and tables, are stated small; an Airtable table's rows state no size. The handbook's traversal chapter says when the check warns.
- 51f4ac4: `listen-fire modules test` now lets your fake see the address your module asked at, so a fake that answers with links to itself (GitHub's notifications do) leads the module back through the test's proxy instead of to a place the module will not send its token.
- 338280c: listen-fire runs a module that offers functions as a WebAssembly component, including one added from a registry: `check` knows its functions and `run` calls them, as when the module runs in Node. Before, such a module added from a registry was taken for one with records, and `credential add` told you to connect it.
  
  `listen-fire modules test` now tests a module that offers functions: it runs the programs in the module's `kit-calls` folder (`lf.kit.calls`), fails when a function is called by none of them, and runs the passes that break the service's answers. A module that calls no service may leave `fake` and `credential` out of `lf.kit`; those passes are then reported as not applicable. A module with records and no `lf.kit.fake` is refused in the same words as before.
  
  A pass that broke nothing no longer says `pass`, for any module. When the programs sent no request of the kind the pass breaks (a module that only reads has no write to break), the pass says `not applicable` and why, for example `not applicable: no write was sent`, and counts as neither a pass nor a failure. For a module with records whose write programs send writes, the output is unchanged, except that a pass which troubled no request is reported `not applicable` where it said `pass`, for a whole pass or for one program inside a pass.
- 5f367c4: A record comes with the fields the program reads. The request for a step's records (`getRelated`, `iterateRelatedPage`) may carry `fields`, and each record answered may carry their values in `fields`; the engine reads a value that came with a record and calls `getFieldValue` only for one that did not. The kit's `relatedWithFields` builds such a record. Airtable sends every named field; Slack sends the fields it holds and leaves out the three that ask Slack. Within adapter protocol version 2, additive: a module that ignores the member works as before.
- Updated dependencies [dde1d33]
- Updated dependencies [51f4ac4]
- Updated dependencies [338280c]
- Updated dependencies [5f367c4]
- Updated dependencies
  - @listen-fire/movement-lang@0.18.0

## 0.17.2

### Patch Changes

- `listen-fire` stores a file a plugin module answers under a safe name on disk: `/`, `\` and control characters in its name are replaced or dropped, `.` and `..` become `file`, and a long name is cut, keeping its extension. The name the file carries is unchanged. Before this, a module could answer a file named `../../x.txt` and `listen-fire` would write it outside the file store's folder. The three packages carry no change of their own: they move with the language's one version.

## 0.17.1

### Patch Changes

- 0d158ef: A walk the engine limits stops asking a module for pages once it has the records its `LIMIT` needs, when the module reads page by page, the `LIMIT` is a number, zero or more, the edge declares no count, and the `ORDER BY` is absent or a plain field of the records walked to that is the edge's declared natural order (the edge is described and leads to one type of record) on a field declared a number that is never absent. The records answered do not change; a failure on a page the engine no longer asks for no longer fails the run. A recorded walk's trace entry (`block`) gains `pages`, the pages it read.
- f734563: Starting a run of a program that holds a deeply nested map no longer takes twice as long with each level (new in 0.17.0: 0.18 s at 16 levels, never finishing at 30). The type saved beside each variable for a parked run is left unsaved past 10,000 parts, so a resume checks the whole program text where code ahead names that value.
- abaddec: A timestamp as Postgres prints it, `2026-03-12 10:00:30+01` (an offset of hours alone), is read as the instant it names, the same as `2026-03-12T10:00:30+01:00`. It was read as its date and nothing else, so `DateTime.parse` answered midnight and a sort, a total or a comparison found no instant in it.
- 1c355df: `type` names any type, as TypeScript's alias does (`type Score = <number | null>`, then `<Score[]>`), and a list whose members may be absent is written `<(number | null)[]>`. Such a list no longer fits `<number[]>` in a typed variable, an argument or a `return`: declare `<(number | null)[]>`, or keep the members that are present with `filter(xs, (x) => x != null)`. `| null` now follows a record type written out and a union of records, and written choices go in place, `s: <"Seed" | "Series A"> = …`. The parsed program gains a `nullable` and a `choices` kind of written type, `nullable` on a union, and `type` on a `type` declaration that names anything but written choices.
- 9c6145f: A program may handle a write a system refused: `write deal { Stage: "Closed" } else (why) { … }` runs the block instead of failing the run, when the module refused with a kind its record type declares. A module declares each record type's refusals (`refusals` on its descriptor), and the catalog snapshot gains an optional `refusals`, which a 0.17.0 reader refuses. A host copies the module's code into `detail.code` and its refusal into `detail.refusal`; the TypeScript host does that in process and over the wire, and reads `refusedBy` on the engine's failure `MOVENG_WRITE_REFUSAL_UNDECLARED` (a handler is written and the module refused with a kind its type never declared), which `MovementEngineErrorCode` now lists and whose `cause` is the refused call's error. A handled refusal is a `write` trace entry with `outcome: 'failed'` and the optional `refused` kind, at every recording option. Also in this release: a field compared with a written text narrows a value that is one of several records (`if (r.Kind == "Hold") { r.Rule }`), and a comparison that can never be true is refused (`MOV_ENUM_UNKNOWN_VALUE`).
  
  The parsed program gains `refused` on a write (a `RefusalHandler`: the bound `name`, its `nameSpan` and the handler's `body`), and the catalog types gain `refusals` (a `RefusalSchema` per kind: `kind`, `description`, `fields`). A field read off a parenthesised value is the `field` expression the parsed program already had, so it adds no member. The description's legend gains a clause, `refuses K { fields } a write of the record may be refused as K`, which changes the first line of every authoring digest.

## 0.17.0

### Minor Changes

- ab76c34: The engine's logger reads no `process` where there is none: a module built as a WebAssembly component loads it, and its host takes the lines. The core needs Node 24.20 or later (`>=24.20.0 <25`), a break this release makes, with the new key (the CHANGELOG): the toolchain and its tests run on Node 24 only. This release carries `@listen-fire/module-runtime`'s patch (`Queue` without Node's `EventEmitter`).
- 698af9b: The `fire` statement, and `fire` as a reserved word (a binding, parameter, alias, import or function called `fire` is refused, which a 0.16 program may have): `fire Name(arguments)` starts a new run of a top level function on the text the project holds now, and the firing run carries on. Four checker codes (`MOV_FIRE_NOT_FUNCTION`, `MOV_FIRE_NOT_TOP_LEVEL`, `MOV_FIRE_CLOSURE_ARG`, `MOV_FIRE_OUTSIDE_FUNCTION`) and four engine failure codes (`MOVENG_FIRE_CAP`, `MOVENG_FIRE_MISSING`, `MOVENG_FIRE_MISFIT`, `MOVENG_FIRE_UNSERVED`). The host families gain the optional `runs` family with the method `fire`, a run's input gains `args`, and the run trace gains the kind `fired` and moves to version 2. The committed wasm artifact carries the change.
- 159338b: The host's plain model entry is removed. `ai(…)` was its only caller, and 0.17 refuses `ai(…)`, so nothing could reach it. A host deletes `llm.client` from `EngineHost['llm']`, and `pricedModels({ client, extractCall })` is `pricedModels({ extractCall })`; `HOST_FAMILIES` no longer lists `llm.client`, and `ModelClient`, `LlmClient`, `LlmCallInput` and `HostLlmClient` are gone. `@listen-fire/anthropic` drops `makeAnthropicLlmClient` and keeps `makeAnthropicExtractCallClient`. A host that still passes `client` gets a TypeScript error. The committed wasm artifact carries the engine side.
- a77b0ab: 0.17.0, a new compatibility key: every built in function is named for the type it works on (`Number.sum`, `Date.earliest`, `Number.toText`, and the old names refused with their rewrites), `ai(…)` is removed, an edge says how many records it holds (the engine fails a run where a module answers otherwise), a read over many is a list for none and for one record, a list is refused where one value is taken and in text and as a condition or a fallback, a call after a dot is refused, a name called `fire` or by another statement word is refused, `CONTAINS` is retired for `List.includes` and `Text.includes`, and so is every `IN` inside a walk's brackets but a field of the record against a list, a list field the catalog does not mark possibly absent reads as `[]`, `x?.F` through a record that may be absent may itself be absent, `listen-fire upgrade` writes unasked only the rewrites that mean exactly the same, `first` and `last` over a walk in no order are refused, `...` of one value is refused, and the `fire` statement is added. A pin of `0.16.x` is refused by name ("validate it under 0.17.0 and upgrade it"). The catalog gains the optional `holds` on an edge and `fieldFunctions` on a writable root, and a module's reference gains `neverEmpty`. The wasm artifacts are rebuilt. The guide is `docs/language/migrating-to-0.17.md`.

### Patch Changes

- 2b7c369: `PROTOCOL_MINOR` is 11, adapter protocol 2.11, which names the two kinds of failed write. `listen-fire` records which kind a failed write was; the Node engine reads either code as a failed write. A host refusing a newer module now says it speaks 2.0–2.11.
- b37f754: The lock contract's shared cases ship as `conformance/module-lock.json`: what a reader of `lf.lock` and `lf-modules/` decides, case by case, which every host that reads them runs. A host in Node reads them with `require('@listen-fire/engine-contracts/conformance/module-lock.json')`. Any other host finds the file at `dist/conformance/module-lock.json` in the package.
- a0f348a: The lock file and installed folder of `listen-fire add` are a contract, version 1, exported as `MODULE_LOCK_VERSION`.
- b1784b5: `module-kit` exports `WriteNotAppliedError` (the vendor refused the write, or it never reached the vendor: sending it again is safe) and `WriteMayHaveAppliedError` (the write may have been applied: sending it again may apply it twice). A served module answers them as `write_not_applied` and `write_may_have_applied` (not retryable), and a write error under a module's own wrapping error keeps its code. So does a write error, or a credential refusal, thrown by another copy of module-kit: it is known by its name. `engine-contracts` holds the two codes.
- 86e7759: `engine-contracts` holds a file's spelling on a module's wire: `DOCUMENT_STORE_OWNER`, `wireFileSource` and `wireFileRef` (the owner type and handle, never this side's credential or construction args). The engine's served-module client and module-kit's component host both use it.
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.
- Updated dependencies [ab76c34]
- Updated dependencies [698af9b]
- Updated dependencies [980fdcd]
- Updated dependencies [5afce5c]
- Updated dependencies [96e94a2]
- Updated dependencies [4f2cd79]
- Updated dependencies [a77b0ab]
- Updated dependencies [2594aab]
  - @listen-fire/movement-lang@0.17.0

## 0.16.5

No changes in this release.

## 0.16.4

No changes in this release.

## 0.16.3

No changes in this release.

## 0.16.2

### Patch Changes

- 9377d5b: `RunInput` gains `recording` (`{ level: 'none' | 'places' | 'values' }`, with optional caps), and the run's trace becomes a contract of its own: `RUN_TRACE_VERSION` (1) and the `run-trace` entry in `CONTRACTS` (docs/contracts/run-trace.md). A write's field provenance gains `file` on a `literal` origin from `places` on. Nothing changes for a host that sets no recording option.

## 0.16.1

### Patch Changes

- c017316: The check answer lists each walk a function makes from a connection (`walks`): the function, the connection and its module, where it is written, whether it is a wait, and each hop as a listen plan's (its edge, the record types it leaves and lands on, its alias and its WHERE whole). A walk inside `exists(…)`, a call's argument, a hop's WHERE or a closure is listed; text in a string never is. `functionWalksOf(answer)` (`@listen-fire/engine`) reads them, typed by `FunctionWalk` and `WalkHop` (`@listen-fire/engine-contracts`); with `isPurePredicate` a host tells whether the engine hands a hop's WHERE to the module.
- 4cd55d2: The adapter protocol and the catalog's field type say what `required` (a write must give the field) and `mayBeAbsent` (a read may find it missing) mean, with an example each. A field a read may find missing needs `mayBeAbsent`, whatever `required` says.
- 4a2026c: The listen judge no longer fires a listen whose earlier hop is filtered by a WHERE the arrival does not carry the record for (a hop its plan marks `resolved` that `carries` does not name). Only the host can judge that hop, by listing its members and keeping the arrivals under those that match. An arrival is now judged on such a plan only when its host says it did that (`scoped: true` on the judge's arrival; `listenFires` takes it as `delivery.scoped`). Without it, the verdict is `{ undecided }` where it was `{ fires: true }` for every member alike. listen-fire scopes arrivals itself and is unchanged; the embed kit already refuses such a listen at save.
- 34a21d0: The adapter protocol and the catalog's field type say what `enumValues` (closed: an unlisted value is an error; `cardinality: "many"` for a list of tags) and `knownValues` (open: an unlisted value warns) do.

## 0.16.0

### Minor Changes

- Release 0.16.0, a new compatibility key: brands, pure host functions in a listen's filter and a wait's `WHERE`, the judge asking the host for their answers, and who acted as a claim in place of `Actor`. The language's changelog (`CHANGELOG.md`) carries the entry and `docs/language/migrating-to-0.16.md` the guide from 0.15.

### Patch Changes

- Updated dependencies
  - @listen-fire/movement-lang@0.16.0

## 0.15.3

### Patch Changes

- 27fcf14: Adapter protocol 2.9: an actor identity may carry `proven`, true when the module checked that the source system vouches for it. `normalisedActor` and `ACTOR_FIELDS` turn an identity into the `Actor` fields a host offers (`docs/contracts/actor-field.md`). `PROTOCOL_MINOR` is 9.
- 6882160: `normalisedActor` trims one named set of characters, the same one `lf` trims, so an address with a byte order mark or a next line character reads the same in both. JavaScript's `trim` alone stripped U+FEFF, and Rust's alone stripped U+0085.

## 0.15.2

### Patch Changes

- 430fec9: The engine's artifact carries the deep-recursion fix. A run that goes deeper than the WASM engine's stack holds ends with `CallDepthExceeded` (`MOVENG_CALL_DEPTH`, `stackRanOut: true`, its message saying the engine's stack ran out) where it crashed before, on the engine's own check or, when V8's stack runs out first, by the host. `movement-lang` exports `EngineStackRanOut`, what an engine segment throws for the second. The shadow stack goes from 2 MiB to 3 MiB, so whatever fitted before still does.
  
  A value nested past 3,000 levels is refused as it crosses to the host, by name. This ships in a patch and not under a new compatibility key: the rule about a tightened engine rule does not apply, since the cap refuses only what crashed before.
- 45a5957: Adapter protocol 2.8: a slot request may carry `hostRelease`, the release of the runner that sent it (`SlotRequestEnvelope`); one without it did not state its sender's release (a runner before 0.15.2, or a host or module that does not set it). `PROTOCOL_MINOR` is 8. `SlotClient` (`@listen-fire/engine/public/module-wire`) takes an optional `hostRelease` and sends it when set.

## 0.15.1

No changes in this release.

## 0.15.0

### Minor Changes

- 2efc8c2: 0.15.0, a new compatibility key: a word an expression reads as itself is never a name, `coalesce` is typed as `a ?? b`, a `List.groupBy` or `List.keyBy` key that may be absent is refused, `first`, `[0]`, `Text.join` and `reduce` over the records an unordered walk's block answers, or over a list literal spreading them, are refused, a built-in inside walk brackets is spelled as outside them (`LENGTH` of a list there as `count(xs)`), and a built-in that can answer nothing (given a value that may be absent, text it may read no date from, or a pattern or money figure that may not match) types its answer `T | absent`. The engine package's schema projection types a field a record may not hold (`mayBeAbsent`) as `T | null` where it is read and `T` where it is written. A pin of `0.14.x` is refused by name ("validate it under 0.15.0 and upgrade it"). The wasm artifacts are rebuilt.

### Patch Changes

- Updated dependencies [fa0d26d]
- Updated dependencies [2efc8c2]
  - @listen-fire/movement-lang@0.15.0

## 0.14.2

### Patch Changes

- The listen judge reads a listed hop's record from the arrival when the plan says the edge carries it, finding a carried parent by its record type.

## 0.14.1

### Patch Changes

- 0817092: `RemoteAdapter.preprocessInbound` is typed as what the wire answers, `{ events, arrivals?, checkpoint? }`, not only the 0.12 events. `engine-contracts` exports the answer as `PreprocessedInbound`, and `Adapter.preprocessInbound` returns it.

## 0.14.0

### Minor Changes

- 0.14.0, a new compatibility key: a field is never read through a value that may be missing (`?.`), a walk off a union lands on one of its members (`is` narrows it), `lazy` and the loop guard slot are retired. See docs/language/migrating-to-0.14.md.

### Patch Changes

- 0a9e7fd: The `Adapter` type matches adapter protocol 2.6's subscriptions for an edge's arrivals. `removeEventSubscription` and `refreshEventSubscription` take either an edge's input (`edge`, `filter?`, `scope?` a record id, as `ensureEventSubscription` does) or the 0.12 webhook's (`scope` a `{ base, table }` record), so a module class that requires `edge` is assignable to `Adapter`. New types: `EdgeSubscription`, `EnsureEdgeSubscriptionInput`, `RemoveEdgeSubscriptionInput`, `RefreshEdgeSubscriptionInput` (module-kit re-exports them).
- Updated dependencies
  - @listen-fire/movement-lang@0.14.0

## 0.13.1

### Patch Changes

- 3bbff43: A field that declares `changedIn` may also declare `unchangedValues`, the values that mean what they always did. A check for an upgrade does not warn (`MOV_FIELD_MEANING_CHANGED`) where a program compares the field only with literals among them (`==`, `!=`, `CONTAINS`, `IN`); the checker compares the literal with the list and reads nothing into its spelling. Gmail declares its own labels (`INBOX`, `UNREAD`, `STARRED`, `IMPORTANT`, `SENT`, `DRAFT`, `SPAM`, `TRASH`, `CHAT`, the five `CATEGORY_` tabs) for `Labels`, so a 0.12 listen on `INBOX` upgrades and moves the pin without `--all`, while one on a custom label's id still holds it.

## 0.12.13

### Patch Changes

- The command is now `listen-fire`, no longer `lf`: every message, hint, description and handbook page that tells someone what to run names `listen-fire` (for example `listen-fire connect s3_files`, `listen-fire credential add --module webhook <name>`). Module names (`@lf/…`), `lf.yaml`, `.lf/` and `LF_*` variables are unchanged.

## 0.12.12

No changes in this release.

## 0.12.11

No changes in this release.

## 0.12.10

### Patch Changes

- 1cddbb8: A module's `checkInbound` answer can carry `deliveryId` in TypeScript: `InboundCheck`'s `accepted` outcome has it, and module-kit's `accepted(events, { deliveryId })` sets it. The wire and `lf` already took it (a repeat under the same id is answered `duplicate: true` and runs nothing). Additive.

## 0.12.9

No changes in this release.

## 0.12.8

No changes in this release.

## 0.12.7

No changes in this release.

## 0.12.6

### Patch Changes

- Adapter protocol 2.N: a module states the protocol minor it uses (`protocolMinor` on its manifest), and lf and the engine speak 2.0–2.2 and refuse a module outside that range by name. lf checks a slot module's protocol at start, so a slot module must answer `manifest` before anything else.
