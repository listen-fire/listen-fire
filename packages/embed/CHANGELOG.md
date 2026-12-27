# @listen-fire/embed

## 0.17.3

### Patch Changes

- A connected system that fails to describe is not asked again by a run or while editing for `limits.describedAfterFailureSeconds` (default 60); the run goes on with the description the host has. A save and an editor's load ask again once `limits.describedJustNowSeconds` have passed. Runs and saves that start together share one describe of a system.
- 1844264: `limits.cancelReadEverySeconds` sets how often, at most, a run's step reads its cancel from the store (default 3, as before). A cancel made in another process that shares the store is noticed up to that late.
- babb858: The peer floor on `@listen-fire/engine` and `@listen-fire/engine-contracts` is 0.18.3, the release that has the `KeptChecks` the host keeps checks in and the cancel gate (`cancellable`) it hands a run. Beside an older engine the host loads and then fails at the first run that reaches either.
- 18b33db: A program run again on the same catalog is not checked again before it runs: each run after the first takes about a third less time on the package's benchmark. `checksKept` on the host's options says how many checks the host keeps (1000 by default). Needs the engine release that carries `RunMovementInput.keptChecks`.
- e7cfa20: The host lists a program's runs that have not finished (`unfinishedRuns`) and cancels a run by its id (`cancel`): a waiting run is ended in the store, as `listen-fire cancel` ends one, and a run in a step stops at its next check. `limits.cancelCheckEvery` sets how many statements a step makes between two checks. A store of the embedder's own needs `runs.list`, `runs.requestCancel` and `runs.cancelRequested` for the two entries; without them, they fail naming the method. Needs the engine release that carries `RunMovementInput.cancelCheckEvery`.
- 0781fc7: `createEmbeddedHost({ engineBuild: 'small' })` runs the process on the size build of the engine file (`movement.small.wasm`, about 40% fewer gzipped bytes, programs about 1.4 times slower); with no option the host runs the speed build. The peer floor on `@listen-fire/movement-lang` is 0.18.3, the release that has `useEngineBuild` for the host to call.
- f4eb076: `save` checks the program with the engine and keeps its answer, and the program's runs and each run that wakes are handed it, so they check nothing while the catalog stays the same. Each connected system is described again once its description is older than the limit for what asks: an hour for a run (`limits.describedForRunSeconds`), five minutes for `catalog(tenant, { purpose: 'editing' })` (`limits.describedForEditingSeconds`), and fetched then for `{ purpose: 'now' }` and every save, one fetched within five seconds counting (`limits.describedJustNowSeconds`). `catalog(tenant)` with no purpose reads as a run does. A describe that fails leaves the last description standing.

## 0.17.2

### Patch Changes

- dc13dd6: A host that embeds the engine reads a record's stamp as the engine does, a type's key else the one name a type shows (`readStamp`), so a module that still stamps names is heard: `listenFires` takes the connection's `schema` and reads the arrival (`arrivalAsRead`), and the waits a carried record owes are looked up by the type its stamp names. The schema projection itself refuses two different types under one id, in the tool's words, so a caller that does not go through `introspectAdapter` is refused too.
- 2a4bd81: A listen's landing and a fire's payload node take each field as the check typed it. The wasm `landing_node`, and `landing_misfits` given a source, take an optional `types`: the check's `resolvedType` stamps of the source, which `landingTypesOf` picks from a check's answer; `landingNode` and `landingMisfits` take it too. The embedded host keeps them when it saves a program, as the optional `SavedProgram.landingTypes`, and reads each landing by them. Narrow break: handed no types, a node whose field borrows a type from a system (`type S = <pipeline-[:Deals]->.Stage>`, then `Stage: <S>`; in place; or a `type` of one) is not read, and says that the field has a type only the check resolves and to save the program again under this release. 0.18.1 read such a field as any value. So on an embedded host a program saved before 0.18.2 whose listen states such a node runs nothing on that listen until it is saved again; its other listens run as before. Every other field type reads as it did.

## 0.17.1

### Patch Changes

- 8d2ab0b: `@listen-fire/embed`, `@listen-fire/module-kit` and `@listen-fire/module-runtime` declare `@listen-fire/engine-contracts` `>=0.18.1 <1.0.0` (they admitted 0.16.6, 0.12.0 and 0.12.0). Each reads names first shipped in contracts 0.18.1: the models door's priced answer (`HostModelPricedAnswer`), the budget refusal's words and code (`BUDGET_SPENT_MESSAGE`, `BUDGET_SPENT_CODE`) and the step call budget's shape (`WireBudgetShape`). Beside earlier contracts the kit and embed loaded and failed at the first call that read one.
- 8d2ab0b: `@listen-fire/embed` declares the least `@listen-fire/engine` it runs beside: `>=0.18.1 <1.0.0` (it was `>=0.14.2`). The role modules call engine functions first shipped in 0.18.1 (`reportRunCostLine`, `remainingRunBudget`, `runIdOfSegment`, `parseJsonReply`) and read `SlotRefused.reason`, so beside an earlier engine the package loaded and then failed at the first role call with `… is not a function`.
- 8d2ab0b: `createEmbeddedHost` takes `fileStore` and `fileLimits`, so a module that declares `files` runs in the embedded host. It refuses such a module when it is given no store. `memoryFileStore`, `ModuleFileStore` and `FileLimits` are exported from the package.
- 8d2ab0b: `createEmbeddedHost` accepts a plugin module in `modules` as `{ plugin, package }`: its functions are listed in the catalog under their package with the spec the module's manifest holds, a call runs through `llm.transforms`, and a file a function makes is kept by `fileStore`. `loadInstalledModules` and `loadVerifiedModules` answer `Array<PackagedModule | PackagedPlugin>`: code that read `.module` off an element without narrowing needs `'module' in entry`.
- 8d2ab0b: `loadInstalledModules` and `loadVerifiedModules` load the installed modules of the models, judge, files and ocr roles that `roles` names, one for each role as lf.yaml's `core:` names it, with its settings (`roles: { models: { module: '@lf/anthropic', settings } }`), and `createEmbeddedHost` fills the engine's parts from them. An installed role module that no role names is not loaded. The role lenders and `loadRoleBytes` are exported by `@listen-fire/embed`. A run that asks a model with no models role fails with `MODELS_ROLE_EMPTY`. In the module kit, a judge component that declares `models` is lent the models role through `loadRoleBytes`'s `models`; a module of another role that declares it is refused in listen-fire's words.
- 2499c7b: `startInstalledNodeModule({ project, name, hostUrl, callDeadlineMs, startTimeoutMs })` starts a module that `listen-fire add` placed as a Node program, after the checks `listen-fire` makes before a start, except the check of this machine's install record, and answers the module for `createEmbeddedHost({ modules })` and a `stop()`. Each started process holds a token of its own in `LF_HOST_TOKEN`; a product's models door asks `startedModuleOf`, `modelsRefusal` and `budgetRefusal`. Each call carries the connection's settings (the `constructionArgs` of `moduleHost`, checked as `listen-fire connect` checks them), and a process that ended on its own is started again at the next call. `loadInstalledModules` leaves a Node module that fills no role for `startInstalledNodeModule`, and `nodeModulesIn` names each.
- 8d2ab0b: `verifyLockEntry({ name, entry, bytes })` checks one lock entry (the JSON text of `modules[name]` in `lf.lock`) against bytes a host keeps, `lockEntryText(lockText, name)` gives that text from `lf.lock`, and `loadVerifiedModules` loads the entries that were answered ready.
- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.
- 06aabfc: What an adapter call spent rides the call's own answer (`adapters.call`'s `cost`), failed call or not, as listen-fire's host answers it, so the run is charged as the answer arrives rather than when the segment closes. `@listen-fire/embed` charges what a module loaded in process charges to `ctx.spend` (a model ask's cost, as the kit charges it) to the run whose step made the call; before, it was dropped.
- 8d2ab0b: A Node host charges a priced call that failed after it was billed by the route listen-fire uses: the meter throws the failure with what the call spent (`PricedCallFailed`), and the host answers the engine `{ error, cost }`, so the run's spend and its cap count it and the run fails with the call's own failure. The embedded host keeps a failed run's spend in its store. An extraction and a judge's ask over a models role (`modelsOverRole`) make listen-fire's price floor and no-cost checks, by the client a module's ask uses.
- 8b9a278: A component that declares `models` is lent the embedder's `moduleHost.models` (`loadComponent`, `loadComponentBytes`, `loadInstalledModules(folder, { moduleHost })`), told which module asks, and refused at load by name without it. Each answer's cost rides the call's own answer. An ask whose budget is spent is refused in listen-fire's words without asking, and the embedder's models may answer that refusal themselves. `HostModels` and `ModuleHostLending` are exported from `@listen-fire/embed`; `BUDGET_SPENT_MESSAGE` and `HostModelPricedAnswerShape` from `@listen-fire/engine-contracts`.
- 8d2ab0b: A Node host's step call to a module carries what the run may still spend on the module's envelope (`budget`), for a component and for a process module, as listen-fire does: a model ask inside a step past the run's cap is refused at the door, and the run parks at its cap. `inStepCall` and `stepCallBudget` (`@listen-fire/module-runtime`, which the engine and the kit both depend on; the kit exports them too) set and read the figure. A plugin module's refused ask answers the engine the budget's refusal. The models lent over a models role refuse an ask whose prompt costs more than its budget leaves. Narrow break: `hostAdapter` takes the run's `ledger`, charges each call's cost to it and carries its budget; before, it dropped the cost.

## 0.17.0

### Minor Changes

- 15e4f77: A module whose package names the credential field that holds its server's address (`lf.addressField`) is lent that address's scheme, host and port in the calls made with that credential, and in no other call. Before, one customer's `baseUrl` let every later call of every customer reach that host on any port. On a Node host a customer's address is lent over https on port 443 unless the embedding program sets `lendAnyAddress`, since a credential's fields are the customer's. listen-fire does not check whether an address is on a private network.
  
  What breaks for an embedding program:
  
  - A credential field named `baseUrl` no longer lends anything by its name. Pass the package's `lf.addressField` as `addressField` to `loadComponentModule` or `loadComponentBytes`. `loadInstalledModules` reads it from `lf.lock`.
  - A customer's address over plain http, or on a port other than 443, needs `lendAnyAddress: true` (`loadComponentModule(path, { addressField, lendAnyAddress: true })`, `loadInstalledModules(folder, { lendAnyAddress: true })`). Without it, `connect` refuses the address and names it, and a request to it is refused with the reason in the call's log.
  - An address with a user name or password in it is refused at `connect`, and lends nothing to a call.
  - `@listen-fire/module-kit`: `InstanceCalls.userHosts` and `hostsOfBaseUrl` are gone. Each running call's entry carries the origins lent to it. `ReachableHosts.user` is now `origins`, a list of origins. `mayReach` takes an origin, `fetchAsModule` takes the URL as written, and `refusedUpdateFields` takes the address field, which a module may not update. `LoadedComponent.fetch` takes `{ url, credentialAddress }`. The loaded module definition carries `addressField` and `lendAnyAddress`. `urlAsTheHostReadsIt` moved to `module-kit/lent_address`, with `originOf` and `lentAddress`.
  - `@listen-fire/embed`: `VerifiedModule` gains `addressField: string | null`. A lock whose manifest names a field the host reads as its own, or no field name, is refused by name.
  - `@listen-fire/engine-contracts`: a case of `conformance/module-reach.json` may say `lendAnyAddress`, the host setting its verdict assumes.
- ec02b55: The embedded host has the run host's `system` unit, as `listen-fire` does: a program listens to `system-[e:Events WHERE e.Kind == "Run Failed"]->` with no import and no connect. The host keeps no facts and has no poller, so nothing arrives until the embedder hands it the facts: `systemEvents(records, { cursor, filter })` makes the arrivals and the cursor to keep from a `SystemRecords` the embedder implements, and `dispatch(tenant, { adapterType: 'system', arrivals })` delivers them. A module registered under the adapter type `system` replaces the unit. The unit's description is `crates/lf/data/system_unit.json`, which both versions read.
- 4f0cd51: A Node program runs a WebAssembly module that keeps state. `@listen-fire/module-kit` lends each call a handle to the state of the credential the call carries, with the same limits and refusal texts as `listen-fire`. A host built on the kit gives `loadComponentModule` and `loadComponentBytes` `declared: { package, capabilities }`, runs each call inside `inCallOrigin(...)`, and supplies a store with the five calls `get`, `entries`, `write`, `deleteState` and `deleteModule`, each naming the tenant. The store does the counting: its `write` checks one change against the limits and makes it in one step, and answers written, changed, or refused by the state, the module or the tenant. The kit keeps no counts. `limitedModuleState(store)` wraps the store with what a module may send, and its `deleteState` and `deleteModuleState` delete one credential's state under every module or every state kept for a module. `memoryModuleState()` is a store to test with, `postgresModuleState({ connect, schema })` keeps state in Postgres in tables it makes on its first call (the kit has no Postgres driver: pass `connect: () => pool.connect()`, lend a connection no other caller uses until it is released, and set a `statement_timeout` on the pool; it was tested on Postgres 16), and `checkModuleStateStore({ open })` drives a store of your own through every rule and answers `{ found, notChecked }`: what it got wrong, and what it could not check, as the bound on a call when the store has no `boundsCalls()`. With a store that passes it, a state's limits are exact across processes, and a module's and a tenant's totals may each be passed by one value for each write in flight. A write and each delete are handed `ended`, which answers whether the call has ended, and a store sends nothing once it answers true. When a store call throws, the module is answered `the module state store failed` and the error goes to the log given at load. A key that holds U+0000 or a lone surrogate is refused. The Postgres store answers a lock or statement timeout, a serialisation failure or a deadlock as `the module state store was busy and changed nothing; try again`.
  
  `@listen-fire/embed` supplies all of it. `createEmbeddedHost({ moduleState })` takes the store, and keeps state in memory without one. Every `connect` with a credential gives the connection a state id, the field `lf_state_id` of the stored credential. Connecting a static credential again over a live connection of the same module keeps its id and values. Any other `connect`, including every OAuth sign in, makes a new id and deletes the old values; `disconnect` deletes them too. Old values are deleted under every module of the tenant, a module no longer registered too. When deleting fails, the error names the old state id, and the new connection stands. A connection made by an earlier release gets its id the first time a module that keeps state is loaded on it, with no reconnect. A vault shared by several processes needs a `writeBack` that honours the record's version. `connect` refuses a credential that names `lf_state_id`, in any letter case. `moduleHost` can no longer supply a state store. Values are not encrypted, so keep tokens in the credential.
  
  Every component a Node host runs now has a time limit of 300 seconds on one call, set with `callDeadlineMs` when loading it. Before, there was none. A call that runs past it fails with `module "{name}" did not answer "{method}" within {seconds}s`.
  
  The lock reader in `@listen-fire/embed` refuses a component manifest whose `capabilities` is not a list of `state` or `connect`, as `listen-fire` does. `@listen-fire/engine-contracts` adds the shared lock cases that carry them.
- 3a51c8b: A module may declare `lf.reachesAnyHost`, one sentence of 1 to 300 characters saying why it cannot name the hosts it reaches. The Node host then lets the module's requests, and the URLs it hands its host to fetch, go to any host over https on port 443. Plain http, other ports and redirects stay refused for a host the module does not name, and the address a name resolves to is not checked.
  
  - `@listen-fire/embed` reads `reachesAnyHost` from a lock's manifest by the rules listen-fire reads it by (any other value, `true`, `false`, `null` and `""` included, makes the lock unreadable), and `VerifiedModule` gains `reachesAnyHost: string | null`.
  - `@listen-fire/module-kit`: `ComponentLoading` gains `reachesAnyHost?: boolean`, `ReachableHosts` gains `anyHost`, and `componentImports` takes `reachesAnyHost`. A copy of a component loaded for named hosts never answers a load that asks for any host, or the reverse.
  - `@listen-fire/engine-contracts` ships `conformance/module-reach.json`, the cases both hosts decide a request by, and `module-lock.json` gains cases for `reachesAnyHost`.
- b696de5: `LF_TOKEN_CALL_TIMEOUT_MS` (or `tokenSettings`) now takes any positive value in a Node host. It stopped the start by name at 25000 or more, because the secrets module client (`SecretsSlotBackend`) holds a lock lease of a fixed 30 seconds. The client now takes `{ leaseMs }`, and `SecretsSlotBackend.leaseFor(callTimeoutMs)` gives one a token call of that time limit ends well inside. An embedder that keeps secrets in a secrets module and sets a time limit of 25000 or more passes it.
- 71687b0: The embed reader reads `lf.lock` formats 1 and 2, and a module's written name, `role=@scope/name`, as a lock key and as a folder under `lf-modules/`. A manifest may hold `role`. A key under `@builtin/` is refused, and a format 1 lock with a role key is refused. `loadInstalledModules` refuses to start a module that fills a role (`MODULE_ROLE_NOT_SUPPORTED`), since this release has no contract for one. `MODULE_LOCK_VERSION` is 2, and the `module-lock` contract supports formats 1 and 2. A reader of an earlier release refuses a format 2 lock with `LOCK_FORMAT_UNKNOWN`.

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
- d3ded37: The reader of `lf.lock` reads a Node module's entry (`node` in place of `source`, `digest`, `checksum` and `manifest`) as listen-fire does, and `loadInstalledModules` and `verifyInstalled` refuse it by name with `MODULE_KIND_NOT_INSTALLABLE`, naming its npm package and saying the embedding does not start Node modules. It was refused as a field written by a newer listen-fire (`LOCK_FIELD_UNKNOWN`), which was false.
- 9fd77df: A credential may be declared `jwtBearer` (adapter protocol 2.14, listen-fire 0.18.0): the manifest says, as data, which field holds the private key, the statement's claims, the token address and how its answer reads, and the host makes the token. The wire schema reads the declaration. The engine's remote host, module-kit's component host and `@listen-fire/embed` read the declaration under the same rules as listen-fire and refuse one that breaks them by name (`CREDENTIAL_DECLARATION_REFUSED`); each makes the token from the key, as listen-fire does, and hands the module the token and never the key.
- 285d77f: `googleServiceAccountCredential(scope)` in the module kit gives the declaration of a Google service account as data: the host signs with the account's private key, posts the statement to `https://oauth2.googleapis.com/token` and hands the module `access_token` and `expires_at`, never the key. A package that declares it lists `oauth2.googleapis.com` in `lf.reaches`. `JwtBearerCredentialDeclaration` is the type of any `jwtBearer` declaration.
  
  A private key left in any other field of any credential is now refused by name (`PRIVATE_KEY_IN_FIELD`) when a Node host hands the credential to a module, as listen-fire refuses it. An embedder that keeps a PEM in an ordinary credential field must move it into the key field of a `jwtBearer` credential, or stop keeping it in the credential. A `jwtBearer` declaration whose kept answer fields (`answer.keep`) name a token (`refresh_token`, `id_token`) is refused. The component host refuses a setting shaped like a private key for a module that declares a `jwtBearer` credential.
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
- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.15.0

### Minor Changes

- 8e494ae: `loadInstalledModules(folder)` loads what `listen-fire install` wrote. It checks `lf.lock` and `lf-modules/` with no network, then loads each module from the bytes it checked, ready for `createEmbeddedHost`. One refused module fails the whole load, by name. `createEmbeddedHost` now refuses two modules of one adapter type, naming both. The `@listen-fire/engine-contracts` peer floor rose because this needs the lock format's version and the current adapter protocol minor from that package, which arrive in its next release.

### Patch Changes

- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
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

## 0.14.1

### Patch Changes

- 216e7f8: An Airtable change carries its base and table (`parents`, each a `Base` or `Table` with `Id` and `Name`), read from Airtable's meta API at the door and kept a minute per base (a rename is carried within a minute, with no schema webhook), and a table's `Changes` declares them (`carries`: its base and table walked to from the workspace, its table alone on a connection positioned at a base). A host that lists no members judges a listen narrowed by base or table from the change alone. The embedded host accepts such a listen: it refuses only an earlier hop whose record the listen's last edge does not carry. Its peer floors on `@listen-fire/engine` and `@listen-fire/movement-lang` rise to `>=0.14.2`, the core whose judge reads that record: an older judge skips the hop and would fire under every table.

## 0.14.0

### Minor Changes

- 89f2ee7: `@lf/system` knows an arrival a listen could not judge that is itself one of its `Arrival Not Judged` events by what landed: a landing with that `Kind` on its own `Events`. Before, it matched a prefix of the record id it minted. `SystemRecords`' `UnjudgedArrival` gains `adapter` (the module the arrival came from) and `landing` (what landed, as its module reported it), both `null` when the host kept none; the records door answers both. `@listen-fire/embed`'s `dispatch` answers each `notJudged` with `adapterType` and `landing`: keep them with the fact. The `Event` record programs read is unchanged.

### Patch Changes

- 83543ba: `connect` names the adapter and the credential itself (``gh = connect `@lf/github` using my_github``, `crm = connect #acme_crm using acme` for a module that is no package), with no `import … from adapters` or `from credentials`; the import form is deprecated and still checks under a `0.13` pin. The wasm checks the new form; the handbook, the modules' examples and the authoring MCP's guidance show only it, and the handbook's programs listen to the `manual` and `cron` units by name rather than connecting them.
  
  `@listen-fire/embed`: a module the host registers from a package (`modules: [{ module: slackModule, package: "@lf/slack" }]`) is connected by that package's name, as on every host; the host's own modules are connected as `#` and their adapter type.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.13.0

### Minor Changes

- 0b21aae: `awaitKeys` is told each head's record type: `AwaitHead` (and `WireAwaitHead`) gains `recordType?`, the record's type as its module names it, wherever the host knows it (adapter protocol 2.6). The embedder names it for a run's trigger from the arrival's landing. A module whose record types number their ids apart qualifies its keys by it, in its answer and in each arrival's `key` alike. A listen judge's skip may carry a `reason` (`{ skips, reason? }`) when the record it carried for that hop is of another record type.
- 165ade5: `dispatch` answers `{ runs, notJudged }`: beside each run's outcome, every arrival a listen could not judge (`{ program, movement, pipeline, arrival, edge, identity, recordId?, reason, deliveryId }`), the fact listen-fire keeps as `Arrival Not Judged`, so an embedder can alert on it or deliver it again. Before, it was one log line. `dispatch` also refuses a delivery it cannot route, naming why: from a module the host was not given, for a connection the tenant does not hold, with an arrival that does not parse, or with one naming no `key` on an edge that is no root of the module's schema. Before, each ran nothing without a word. A run that ends in its first segment clears the waits its delivery opened (a failed one is torn down), as listen-fire does, so a tick's sweep forgets the later arrivals on those records.
- 522f9cf: The embedded host fires a listen by the check's plan of it. `dispatch(tenant, { adapterType, connection?, arrivals })` takes what a module reports arrived, where it took an event; each arrival runs every saved listen on its module and last edge that hears its connection and whose judge (the engine's, as listen-fire's) says it fires. `SavedProgram.listens` (`ListenPlan[]`) replaces `listeners`. `run` lands an Invocation on the manual unit's `Invocations`. A save refuses, by name, a listen in the retired settings form and one whose earlier hop only listen-fire lists. A listen that states the node its landing is runs only on an arrival that fits it. An arrival the judge cannot decide runs nothing and is said through the new `log` option. `Arrival` is re-exported.
- 6fb0ee9: A delivery is one `dispatch` and one store write, as listen-fire keeps it: its arrivals are logged, each run it starts is a work row, and each such run has its trigger's waits opened from the mark before them, so a later item of the same delivery answers a run's `await new` and the trigger never answers its own; the runs its arrivals woke step on in the same call. `arrive` is gone. A listen runs an arrival once: its receipt is taken in the write that starts its run, so a redelivery runs nothing, and a `Delivery.id` already kept runs nothing at all. A run the call does not start (a failed write, a process that died) stays queued and `tick` starts it once a run lease has passed; `dispatch` throws, naming it, and forgets the delivery's `id` so its sender's retry is kept again. The store's `runHost` must also serve `keepDelivery`, `completeKey`, `forgetDeliveryId` and `startArrivalRun` (`memoryRunHostStore` does). A saved program the host cannot read (saved before 0.13, or pinned to 0.12) runs nothing, said with the remedy, and the others still run; a listen a save would refuse runs nothing when a store holds it all the same, said. Each program is read once by its content.
- 504429a: The run host's store (`runHost`) serves stranded waits (docs/contracts/stranded-waits.md): `waits.log` answers `{ wakes, stranded }`, a gone arrival stranding each wait parked on its record; `waits.open` takes a `null` key, for a record already gone, and a park on such a wait strands it; `waits.arrivals` answers no `gone`; and `waits.stranded` answers one run's stranded waits, or every run's a page at a time. A store an embedder supplies implements them; the in-memory store does. It needs `@listen-fire/engine` 0.13.0.
- 46efd84: A wait the engine opens names the record it waits on: `OpenWait` gains `record_id` (`park.waits.open`'s `recordId`), so a store an embedder supplies can keep it with the wait. A store that answers stranded waits answers it as `recordId`.
- 7b48253: A run that awaits a module's listenable edge parks until something lands there: `arrive(tenant, { adapterType, arrivals })` hands the host what one of the tenant's modules says arrived (adapter protocol 2.5), and each of the tenant's runs waiting on it steps on. `tick` steps runs an arrival woke, runs whose timer is due, and runs that owe a race an earlier step left unsettled. An arrival no run waits on yet is kept for an hour, for a run that starts waiting on its record. A step whose last write finds the run taken over by another process leaves the run parked, and its row retries for the run's next holder; a row for a run no longer parked steps nothing. Where a run stands is now its run row in the store's `runHost` (which must also serve `RunRowStore`: `startRun`, `runStatus`), not `EmbeddedRun.status`: a park marks its run parked, and the step that ends a run settles it, each in the same write. It needs `@listen-fire/engine` and `@listen-fire/engine-contracts` 0.13.0 (the run host's waits).

### Patch Changes

- 043aa21: An embedder's catalog build refuses, in an error that names it, a module whose references or entry points declare how a listen reads them in a way that cannot mean what it says (an unknown `delivery`, a polled edge without `pollEverySeconds`, `bounded: false` without `boundedBy`, a `carries` hop that is not there, a `membersChange` that is neither `"pushed"` nor `{ relistEverySeconds }`), and a field of kind `owned` that names no scalar. Such a module used to build a catalog; now `introspectAdapter` throws.
- 16e3776: A run that ends in its first segment leaves no wait behind: the embedded host clears a quiescent run's state and tears a failed one's down, as listen-fire does, where it settled the run row only. A listen reads its connection's schema as listen-fire instantiates it, at the entry position its construction pins (else its unpositioned one, never another credential's), so a connection pinned to a position judges its arrivals by its field ids.
- 80e90e6: A `tick` never forgets an arrival a run that is starting is about to read. A run the host starts takes no lease, so each step now holds the arrival mark it took as it began until it ends, and the sweep keeps every arrival above the lowest mark held.
- eb466a2: `tick` first forgets the arrivals no run awaits (the run host's `sweepArrivals`), so the log does not grow without end. Each arrival's identity is kept for its module's re-send window (`resendWindowSeconds`, an hour when the module declares none), so a re-send of an arrival already forgotten is still a repeat that wakes nothing.
- 35e92b3: A listen's WHERE reads an arrival's fields by the names the program writes, as its run does, also where a module keys its records by its own field ids. The catalog's position carries `fieldIds` (name → id, where the two differ), and each host reads every record an arrival carries by those names before judging it (`named_fields` in Rust, `namedFields`/`namedArrival` in TypeScript, held by both to `conformance/listen-field-names.json`). So `inbox-[e:Emails WHERE e.Subject CONTAINS "Series A"]->` fires: before, an email listen reading any field but `Key` never fired, and nothing said so. An email's arrival also carries its derived `Body`.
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

## 0.12.8

### Patch Changes

- 1e44cfd: A new package, `@listen-fire/embed`: the engine embedded in another product's process as one host. `createEmbeddedHost({ modules, store?, secrets?, engine?, limits?, now?, moduleHost? })` connects a tenant's modules under the names its movements import (`connect(tenant, { name, module, credential })`, each module loaded in process over that tenant's credential); `save` checks a movement against the tenant's catalog, built from its connections and kept until they change or `schemaChanged(tenant)` is called; `dispatch(tenant, { adapterType, connection?, event })` runs every listen that hears the event, narrowed by connection as `lf` routes; `tick(now?)` steps on parked runs whose timer is due. `run(tenant, { program, text? })` runs one program now: every `listen to manual` it declares fires, `text` its Invocation's `Text`; the run host's `manual` unit is in every tenant's catalog, as `lf` builds it in, unless a module of that adapter type replaces it. Its store (connections, saved movements, run records, the run host's store) and its vault are the embedder's, in memory by default. It takes `@listen-fire/engine` as a peer (`>=0.12.0 <1.0.0`). This is the package's first release: `changeset version` takes it from 0.12.7 to 0.12.8.
