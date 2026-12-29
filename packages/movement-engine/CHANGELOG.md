# @listen-fire/engine

## 0.18.5

### Patch Changes

- The engine prepares each expression once a run and sends a run's trace to its host in one `trace.append` just before its next request, where it sent one after each statement. The release's CHANGELOG entry says what a host that shows the trace as the run goes passes to get the old timing.

## 0.18.4

### Patch Changes

- Four programs that checked clean on 0.18.3 and failed at run or were refused later now run or are refused where written; six parse and check messages name the remedy. The release's CHANGELOG entry lists each.

## 0.18.3

### Patch Changes

- b40e7e8: A host that can cancel a run is asked whether it was cancelled as each segment starts, before a statement that follows 256 statements with no ask between, and before a request the run makes of it, except the first request of a statement whose own ask, made just before it, answered no; before, it was asked before every statement. After a cancel, up to 256 more statements that make no request may run before the run stops; no read, write, link, wait or fire happens after the ask that follows the cancel. `RunMovementInput.cancelCheckEvery` sets another number.
- 26df400: A run given no `seed` draws from one made from an id its host's `ids.mint` gives as the segment opens, as a run given no `firedAt` is pinned to its host's `clock.now`. The engine reads no randomness of its own, so a recorded run draws the same numbers again.
- fe8e720: `KeptChecks` keeps the engine's own answer of each passed check and hands it to the run's segment (`RunMovementInput.checkCache`, `ResumeMovementInput.checkCache`), which then checks nothing while its key matches; a segment that checks hands its fresh answer back to the cache. A first run checks once where it checked twice. `KeptChecks.answerOf` answers a check from the cache, making and keeping the engine's answer when none is kept. `rustRunStats.engineChecks` counts how each segment came by its answer.

## 0.18.2

### Patch Changes

- cf06e7c: The engine's schema projection (what an embedder's `introspectAdapter` builds a catalog through) describes every type a module's record field holds, a type the module marks not readable too, as `listen-fire` does. Before, such a catalog was refused at load, because the field named a type the catalog did not describe.
- 1629a3d: A catalog position may say `heldOnly`: the type is described only because a record field holds it (its module marks it not readable). A value written to the field is held to its shape; no program names it, and no listing shows it. `x is <d-[:money]->>`, a parameter, a borrowed type and a node's landing that name it are refused as they were when the catalog held no such type, and the "it has:" lists, the describe output, completion and hover leave it out. Both projections, the tool's and the engine package's, mark it.
- dc13dd6: A host that embeds the engine reads a record's stamp as the engine does, a type's key else the one name a type shows (`readStamp`), so a module that still stamps names is heard: `listenFires` takes the connection's `schema` and reads the arrival (`arrivalAsRead`), and the waits a carried record owes are looked up by the type its stamp names. The schema projection itself refuses two different types under one id, in the tool's words, so a caller that does not go through `introspectAdapter` is refused too.
- 070de1a: The engine's schema projection (what an embedder's `introspectAdapter` builds a catalog through) keys every type by its module's own id and shows its name beside it where the two differ, as `listen-fire` does: two types of one name in one connection are two types. `introspectAdapter` refuses a module that lists two different types under one id, in the tool's words (`oneTypePerId`, new in engine-contracts). A module whose ids are its names gets the catalog it had.
- 2a4bd81: A listen's landing and a fire's payload node take each field as the check typed it. The wasm `landing_node`, and `landing_misfits` given a source, take an optional `types`: the check's `resolvedType` stamps of the source, which `landingTypesOf` picks from a check's answer; `landingNode` and `landingMisfits` take it too. The embedded host keeps them when it saves a program, as the optional `SavedProgram.landingTypes`, and reads each landing by them. Narrow break: handed no types, a node whose field borrows a type from a system (`type S = <pipeline-[:Deals]->.Stage>`, then `Stage: <S>`; in place; or a `type` of one) is not read, and says that the field has a type only the check resolves and to save the program again under this release. 0.18.1 read such a field as any value. So on an embedded host a program saved before 0.18.2 whose listen states such a node runs nothing on that listen until it is saved again; its other listens run as before. Every other field type reads as it did.
- 74ace5b: Two tables a module gives one id, with different fields, are refused by name, naming both members, where the tool kept the first. A write's variant names its type by the name it shows or by its id; a name two types show builds no variant, with a note.
- 2a01718: A listen through an edge that lands on several types watches each type's records when its module stamps a record with the name its type shows: the engine reads the stamp by its one rule (a key, else the name one type shows), where it dropped every such record and the listen watched nothing. A name both types show stops the listen's resolution, naming the stamp and both types. The engine package's projection places a union's members by the names they show, ties by key, as `listen-fire` does, where it placed them by id.

## 0.18.1

### Patch Changes

- e8e5aa0: An adapter call carries the run's budget (`budget`), as a priced call does, and a Node host may answer it a `budget` refusal, which parks the run at its cap.
- 8d2ab0b: `parseJson` and `parseJsonReply`, which read a model's reply as JSON, are exported from `@listen-fire/engine/public/models`. `@listen-fire/anthropic` re-exports them from there and no longer depends on `jsonrepair`; `@listen-fire/engine` does.
- 8d2ab0b: The engine declares the least `@listen-fire/module-kit` it runs beside: `>=0.18.1 <1.0.0`, an optional peer (a host with no module kit is not asked for one). A kit before 0.18.1 never reads the step call's budget, so a capped run beside it passed its cap with no sign. The module's wire carries neither the kit's version nor an acknowledgement of the budget, so the engine cannot refuse such a module at run time; the range is the check.
- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.
- 31f45da: An adapter call whose module's model ask was refused past the budget the call carried (the module answered `budget_spent`, or the kit's `ModelBudgetSpentError` was thrown in process) is answered to the engine as `budget`, in listen-fire's words, with what the call spent, so the run meets its cap.
- 06aabfc: What an adapter call spent rides the call's own answer (`adapters.call`'s `cost`), failed call or not, as listen-fire's host answers it, so the run is charged as the answer arrives rather than when the segment closes. `@listen-fire/embed` charges what a module loaded in process charges to `ctx.spend` (a model ask's cost, as the kit charges it) to the run whose step made the call; before, it was dropped.
- 8d2ab0b: A Node host charges a priced call that failed after it was billed by the route listen-fire uses: the meter throws the failure with what the call spent (`PricedCallFailed`), and the host answers the engine `{ error, cost }`, so the run's spend and its cap count it and the run fails with the call's own failure. The embedded host keeps a failed run's spend in its store. An extraction and a judge's ask over a models role (`modelsOverRole`) make listen-fire's price floor and no-cost checks, by the client a module's ask uses.
- 7c1b371: The models door (`answerModels`) answers listen-fire's refusals in its words: an ask whose budget is zero or less is answered 200 `{ error: { kind: 'budget', message }, cost: [] }` without asking the host's models, and a host whose models throw `HostModelNotLent(module)` is answered 403 `capability_not_lent`. `HostModelCall` may answer the budget's refusal.
- 8d2ab0b: A Node host's step call to a module carries what the run may still spend on the module's envelope (`budget`), for a component and for a process module, as listen-fire does: a model ask inside a step past the run's cap is refused at the door, and the run parks at its cap. `inStepCall` and `stepCallBudget` (`@listen-fire/module-runtime`, which the engine and the kit both depend on; the kit exports them too) set and read the figure. A plugin module's refused ask answers the engine the budget's refusal. The models lent over a models role refuse an ask whose prompt costs more than its budget leaves. Narrow break: `hostAdapter` takes the run's `ledger`, charges each call's cost to it and carries its budget; before, it dropped the cost.
- bcf8863: A call to a module served over the wire (`createRemoteAdapter`) has a deadline, `callDeadlineMs` on its config: 600000 by default, as listen-fire's `callTimeout`, a whole number from 1 to 2147483647, else refused when the adapter is made. A call past it fails with `Remote adapter at <url> did not answer "<method>" within <s>s (callDeadlineMs allows longer)`. fetch's own limits on a call's headers and body are off, so a call that waits longer than 300 seconds is answered when its deadline allows it. The engine depends on `undici` 7.30.2 for that. A call fetch itself fails says so in listen-fire's words: `Remote adapter at <url> could not be reached for method "<method>": <why>`. The config's `settings` are sent on every call as the protocol's `settings`, and a host that may start the module's process again gives `reach`, asked before each call for the address and secret of the process running now.

## 0.18.0

### Minor Changes

- d0ec29d: The Cloud Tasks wake module, the models module (Claude on Vertex, Gemini on Google Cloud, and its Gemini ocr install), the Document AI ocr module and the S3 files module no longer come with listen-fire. Each is an npm package (`@listen-fire/wake-cloud-tasks`, `@listen-fire/models`, `@listen-fire/document-ai`, `@listen-fire/s3-files`) published from a repository of its own, and each README says how to install it.
  
  The way listen-fire starts a module from an `externals/<name>/lf-external.yaml` entry is unchanged, and so is everything about how a project names and connects these four.
  
  ### Breaking
  
  - The four are no longer in the release archive, the Docker image or this repository. The image's `externals/` folder no longer has the entries `s3_files`, `models`, `models_ocr`, `document_ai` and `wake_cloud_tasks`.
  - If you build on the Docker image, or install from the release archive, and name one of the four in `lf.yaml`, the module will not start until you add it yourself: install the npm package into `externals/<name>/`, copy the package's `lf-external.yaml` to `externals/<name>/lf-external.yaml`, and keep the name in `core:` as before. `deploy/lf/README.md` shows the steps.
- ea5c7cc: listen-fire counts each web request of a WebAssembly component that declares `hostLimits` against the limits the component declares, per credential, module, install or team. A request waits for a place for at most 120 seconds. A 429, or a 503 with a `Retry-After`, from the provider holds that credential's next requests. Before, listen-fire refused such a component by name. The three numbers are set with `LF_MODULE_REQUEST_WAIT_MS` (120000), `LF_MODULE_REQUESTS_ASKING` (8) and `LF_MODULE_DECLARED_LIMITS` (16); a value that is not a positive whole number stops listen-fire before it starts. See the adapter protocol's "The limits door".
  
  ### Breaking
  
  - A component may make no web request while it answers its `manifest` call. This holds for every component, whether or not it declares `hostLimits`. A component that does fails to start with `listen-fire sends no web request for a module's manifest call`. No module in this repository does.
  - A module may declare at most 16 limits. A module that declares more is refused when it starts, with `LF_MODULE_DECLARED_LIMITS` named.
  - An external's name may not contain a bar `|`. Rename the folder under `externals/`. The name begins every rate limit key, and a bar would let one name end where another begins.
- 9fd77df: A credential may be declared `jwtBearer` (adapter protocol 2.14, listen-fire 0.18.0): the manifest says, as data, which field holds the private key, the statement's claims, the token address and how its answer reads, and the host makes the token. The wire schema reads the declaration. The engine's remote host, module-kit's component host and `@listen-fire/embed` read the declaration under the same rules as listen-fire and refuse one that breaks them by name (`CREDENTIAL_DECLARATION_REFUSED`); each makes the token from the key, as listen-fire does, and hands the module the token and never the key.
- 36ff726: A declared limit may carry `burst` beside `calls` and `per`: how many calls may go at once, a whole number from 1 to 95% of `calls` less one. `burstRefusal` says why a `burst` is refused, and the manifest's `WireDeclaredLimit` refuses it. `limiter.acquire`'s `limits[]` carry `burst`.
  
  Every limiter keeps `calls` per `per` as a token bucket, not a rolling window: 95% of `calls` usable, a bucket of `burst` or a quarter of that, the rest refilled evenly. The engine's `MemoryLimiter` does (it takes `now` and `random` for tests), and `bucketOf`, `HEADROOM`, `BURST_SHARE` and `RETRY_SPREAD` are exported from `public/limiter`; `windowCost`, `inWindow`, `windowRetryAt` and `WindowCall` are removed. A refusal's `retryAt` gains up to a tenth of its wait at random. `limiterContractCases` changed with it: a limiter that passed the old cases fails the new ones.
- 9fcb9cc: `RpcLimiter` speaks the limiter slot's wire of 0.18.0: a throttle sends how long (`{ key, forMs }`) and a refusal is read from how long (`{ granted: false, retryAfterMs }`), each turned into an instant by this process's clock, because a limiter module may keep another clock. A refusal with no `retryAfterMs` (a limiter of the earlier wire) is refused by name. The `Limiter` interface keeps instants. `holdForMs`, `grantOf`, `heldUntil` and `wireGrant` are the conversions, for a host and for a limiter served from TypeScript.
- 86c3563: `listen-fire` refuses one answer from a module above `maxAnswerBytes` (`lf.yaml`, 16777216 bytes by default) with `ModuleAnswerTooLarge`. It holds for the adapter and plugin calls a run makes, from a module served as its own process and from a WebAssembly module. It does not hold for a role module's answers or for the bytes of a file. A write whose answer is refused after the request was sent reads as one that may have been applied, so `listen-fire runs rerun` needs `--force`. A value that cannot be read stops `listen-fire` when it starts, naming the setting.
  
  ### Breaking
  
  - From 0.18.0 an answer from a module is read only up to `maxAnswerBytes`; before, it was read whole with no bound. Why: an answer read whole could be of any size. What to change: nothing, unless a module answers more than 16 MiB; then page the list in the module, or write `maxAnswerBytes` in `lf.yaml`.
- e603dcf: `listen-fire add`, `install` and `update` install a module that runs as a Node process from the modules list, with the person's own npm, after a warning and a question. The warning says that listen-fire does not limit what the module does: it can reach any address, read and write any file the user can, and start other programs. `--yes` answers for a script and the warning is still printed. With no terminal and no `--yes`, the command is refused (`NODE_MODULE_NOT_CONSENTED`). `listen-fire modules show` prints what a module is, before install from the list's entry and after from `lf.lock` and the installed folder, and `--packages` lists every package. A role module that runs as a Node process is held to the same answer size as a WebAssembly one. `update` refuses a newer version of the other kind (`UPDATE_KIND_CHANGES`); `add <name>@<version>` takes it.
- 39d63ea: A `resolveEntity` candidate may carry `exact` (adapter protocol 2.13, listen-fire 0.18.0). `true` says the module's own rule found this record, and `unique by (FUZZY …)` takes it without asking the judge when it is the only exact candidate, even beside near ones; `false` says it is never taken without the judge; a candidate with none is compared on the written fields as before. Two exact candidates go to the judge. A value that is not `true` or `false` fails the write by name. A module states no minor for it: an older host ignores the member and asks the judge.
- 86c3563: A run's limit counts requests to outside systems: `maxRunRequests` in `lf.yaml`, 10,000 by default, kept across the run's waits. A run that passes it fails with `RunRequestLimitExceeded` (the host's answer kind is `request_limit`). A request is counted where it is made: the requests a Node served module states in its answer's `requests`, or 1 when it states none; each web request of a WebAssembly module, whether or not it declares `hostLimits`; the host's read of a file link; a token refresh the host sends; a `fire`'s file fetches. Calls to a model, the judge and text from scans are priced by the run's cost limit and are not counted. The embed host and the fragment API have no request limit. A value in `lf.yaml` that cannot be read stops `listen-fire` when it starts, naming the setting.
  
  The module kit states `requests` on every answer: the web requests the call sent through `ctx.fetch`, retries included, and not the requests to the host's own address. `PROTOCOL_MINOR` is 12 (adapter protocol 2.12, a host behaviour: a module states no minor for it); an older host ignores `requests`, and a host refusing a newer module says it speaks 2.0–2.12.
  
  ### Breaking
  
  - From 0.18.0 a run's limit counts requests to outside systems, not calls to modules. Why: the limit of 2,000 calls to modules stood in for three different costs and stopped an ordinary program, one that read three fields of each deal failed at 334 deals. What to change: nothing, for a program that stopped at 2,000 calls; set `maxRunRequests` in `lf.yaml` to use another number.
  - `REMOTE_ADAPTER_MAX_CALLS_PER_RUN` is retired. A host that sets it refuses every run, naming it. Unset the variable, and write `maxRunRequests` in `lf.yaml` if you need another number.
  - The failure `AdapterCallCeilingExceeded` is now `RunRequestLimitExceeded`: it is another limit, not a new text for the old one. Change anything that looks for the old name. The Rust host answers the kind `request_limit` where it answered `call_ceiling`; only the TypeScript host still answers `call_ceiling`.
  - A run's count is kept in the store, so a store module must answer `runs.requests` and `runs.addRequests` (a separate entry below).
- 86c3563: The store slot keeps a run's request count across its waits, as it keeps its spend: `runs.requests` answers it and `runs.addRequests` adds to it ([the store slot](../docs/contracts/store-slot.md)). listen-fire's sqlite store gains a column `requests_made` on its runs, added to an older state file as the spend column was, and the Postgres store's migration 23 adds `lf.trigger_run.requests_made`.
  
  ### Breaking
  
  - From 0.18.0 a store module must answer `runs.requests` and `runs.addRequests`. Why: a run's request limit is kept across a wait, and the count lives with the run. What to change: a store module built outside this repository adds the two methods (the Rust kit's `Store` trait gains `requests` and `add_requests`, both required). A run fails by name when the store does not, with `the store module … does not answer runs.addRequests, which listen-fire 0.18 needs`.
- 86c3563: A module that stops a walk at a ceiling of its own can say so. The last page of `iterateRelatedPage` may carry `more: true`, and an edge may declare a `ceiling`, the most records one walk answers (adapter protocol 2.12). A walk a module cut fails with `MOVENG_WALK_CUT` unless its `LIMIT` was reached and the module sorts in the walk's order; one the engine sorts fails, with a sentence added to the text. The same holds for a walk inside an expression and for an `EXISTS` over a module that streams: they now read through the paged call. A module that offers only `getRelated` cannot say it cut, and its walks are not checked.
  
  `listen-fire check` warns of a hop over an edge that declares a `ceiling` with no `LIMIT` within it, or with an `ORDER BY` the module does not apply (`MOV_WALK_CEILING`): "Every run reads at most N records of 'X', the module's own ceiling; with no LIMIT the run fails when there are more." The module applies a walk's order when the `ORDER BY` is the edge's declared natural order, its field and direction, whatever the field's type.
  
  A walk's kept records are one count for the walk statement, across its start records and hops, against `MOVEMENT_MAX_COLLECTION_ITEMS` (1,000,000 by default). The walk fails while it fetches, naming the walk, and not after every record is held.
  
  ### Breaking
  
  - From 0.18.0 a walk a module cut at its own ceiling fails with `MOVENG_WALK_CUT` where it used to end short without a word. Why: a program that read the first records of a list as if they were the whole list gave a wrong answer and no sign of it. What to change: add a `LIMIT` with an `ORDER BY` the module applies, narrow the `WHERE`, or raise the module's ceiling setting (Gmail's `search_ceiling`).
  - From 0.18.0 a walk inside an expression, and an `EXISTS`, over a module that streams reads through the paged call, so a cut list fails them too. An `EXISTS` stops at the first record that holds and is then true; over a cut list it fails only when no record it read holds: narrow the `WHERE`.
  - From 0.18.0 a walk that keeps more than `MOVEMENT_MAX_COLLECTION_ITEMS` records fails while it fetches. What to change: nothing, unless a walk held over a million records; then narrow it.
- 0.18.0, a new compatibility key. Its breaks: the download carries no adapter module and no plugin but `web`, so each is installed with `listen-fire add`; `@lf/forms` is removed; `@lf/email` is split into `@lf/resend` and `@lf/mailgun`; `@lf/google-sheets` is part of `@lf/google-drive`; the Telegram module has no linked identities; listen-fire builds no model client in, and the Anthropic client is the module `models=@lf/anthropic`; the Node judge, the Node Postgres limiter and four Node modules leave the release, and a project adds the module that replaces each; WhatsApp is reached through Meta only; a module that fills a role is written `role=@scope/name`, and the parts built into listen-fire are named for the role they fill (`store=@builtin/postgres`, and an old name is refused with its new one, `BUILTIN_NAME_RETIRED`); the Slack module's environment variables are settings; `@lf/system` is the unit `system`; the Affinity module asks no model and its `Full name` is read only; every Postgres address requires TLS unless it says `sslmode=disable`; the limiter slot's wire carries lengths of time, a `limiter.acquire` needs `holdMs`, and a declared rate is a token bucket; a run's limit counts requests to outside systems; a module's answer is refused above `maxAnswerBytes`; a walk a module cut at its own ceiling fails; a private key in an ordinary credential field is refused; a `fire` stores the files it passes, a file read that cannot get the bytes fails the step, and a stored file nothing mentions is deleted; a credential field named `baseUrl` no longer lends its address by that name; a WebAssembly module a Node host runs has 300 seconds for each call; the lock reader in `@listen-fire/embed` refuses `capabilities` it does not know; the modules read a list to its end or fail, and a write that may have been made is not sent again. A pin of `0.17.x` is refused by name, and `listen-fire upgrade` moves it once every file checks clean. The wasm artifacts are rebuilt. The guide is `docs/language/migrating-to-0.18.md`.

### Patch Changes

- Updated dependencies [6b52705]
- Updated dependencies [15e4f77]
- Updated dependencies [9fd77df]
- Updated dependencies [285d77f]
- Updated dependencies [1e579b2]
- Updated dependencies [36ff726]
- Updated dependencies [c072086]
- Updated dependencies [4f0cd51]
- Updated dependencies [3a51c8b]
- Updated dependencies [39d63ea]
- Updated dependencies [585ff7e]
- Updated dependencies [86c3563]
- Updated dependencies [b696de5]
- Updated dependencies [86c3563]
  - @listen-fire/engine-contracts@0.18.0
  - @listen-fire/module-runtime@0.13.0
  - @listen-fire/movement-lang@0.18.0
- The host this package wraps around the native engine hands the judge's answer on as the judge gave it. An index that is not a whole number (`"0"`, `0.5`) used to be turned into `null`, so the write was created with no note. Now the engine notes it, as on every other host: `judge unavailable: the judge answered "0", which is not a candidate's number; created rather than merged`.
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
- Updated dependencies [71687b0]
- Updated dependencies
  - @listen-fire/movement-lang@0.18.0
  - @listen-fire/engine-contracts@0.18.0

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
- 86e7759: `engine-contracts` holds a file's spelling on a module's wire: `DOCUMENT_STORE_OWNER`, `wireFileSource` and `wireFileRef` (the owner type and handle, never this side's credential or construction args). The engine's served-module client and module-kit's component host both use it.
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.
- Updated dependencies [2b7c369]
- Updated dependencies [ab76c34]
- Updated dependencies [698af9b]
- Updated dependencies [b37f754]
- Updated dependencies [a0f348a]
- Updated dependencies [b1784b5]
- Updated dependencies [980fdcd]
- Updated dependencies [159338b]
- Updated dependencies [5afce5c]
- Updated dependencies [96e94a2]
- Updated dependencies [4f2cd79]
- Updated dependencies [a77b0ab]
- Updated dependencies [2594aab]
- Updated dependencies [86e7759]
- Updated dependencies [72e3623]
  - @listen-fire/engine-contracts@0.17.0
  - @listen-fire/movement-lang@0.17.0

## 0.16.5

### Patch Changes

- 0a2ec2b: The schema projection files the write shape of a type nothing may create under `updateShapes` when its adapter updates in place (`supportsInPlaceUpdate`), so the checker can hold `write t { … }` to the type's fields. Such a type is in neither `writableRoots` nor `createShapes`, which still say what may be created.

## 0.16.4

### Patch Changes

- d803b27: The Rust host shim reads a recorded `write` entry's new `into` member (the graph the run built that it went into: `{ name, path }`), and the trace types carry it. A recorded collection function's parameters reach the host as `assign` entries at each member's address, at `values`. From `places` on, a collection built-in (`map`, `filter`, `reduce`, `List.groupBy`, `List.keyBy`, `sort`) reaches the host as a `block` entry (`root` its name, `positions` its members, `recorded` how many the trace follows), which the shim reads as a walk's; the trace types say so.

## 0.16.3

### Patch Changes

- a997320: The engine's shim tests read the `values` trace's new `call` entry for a fired function and its block names. No change to the shim's own behaviour.

## 0.16.2

### Patch Changes

- 9377d5b: The Rust host shim reads a recorded run's trace: the recording option reaches the engine through `RunInput`, and every recorded entry kind (with its address and place, a write's `writeIndex`, a gate's `reads`, a block's `landed`) is validated and handed to the host's trace. A trace of another run-trace version is refused by name. Without the option the trace is as it was.

## 0.16.1

### Patch Changes

- c017316: The check answer lists each walk a function makes from a connection (`walks`): the function, the connection and its module, where it is written, whether it is a wait, and each hop as a listen plan's (its edge, the record types it leaves and lands on, its alias and its WHERE whole). A walk inside `exists(…)`, a call's argument, a hop's WHERE or a closure is listed; text in a string never is. `functionWalksOf(answer)` (`@listen-fire/engine`) reads them, typed by `FunctionWalk` and `WalkHop` (`@listen-fire/engine-contracts`); with `isPurePredicate` a host tells whether the engine hands a hop's WHERE to the module.
- 8bccb74: The docs say what a check answers: a clean or warning-only check answers with its diagnostics, and a check with an error throws `MOVENG_CHECK`, its error diagnostics (each with its span) in `details`.
- f2d41bc: The engine's log lines go to stderr by default, never stdout, which belongs to the program that embeds it; `routeEngineLogsTo` takes them as before. The line each run logs (`movement engine: engine=rust run=… outcome=…`) is at debug, so outside development it is not logged at all.
- 6aa3037: A listen can fire a function the listening file imports (`import { frog } from "lib/frog"`, then `listen to … fire frog`). Such a listen checked clean, but every run of it failed `MOVENG_NOT_FOUND`. The engine now runs the function its import binds, in its library's scope, an aliased import (`{ frog as f }`, fired as `f`) by its local name. The check stamps the waits off the function's parameter in its library, and `triggerAwaitsOf` reads them there when it is handed the check's `link` (a new optional input).
- 4a2026c: The listen judge no longer fires a listen whose earlier hop is filtered by a WHERE the arrival does not carry the record for (a hop its plan marks `resolved` that `carries` does not name). Only the host can judge that hop, by listing its members and keeping the arrivals under those that match. An arrival is now judged on such a plan only when its host says it did that (`scoped: true` on the judge's arrival; `listenFires` takes it as `delivery.scoped`). Without it, the verdict is `{ undecided }` where it was `{ fires: true }` for every member alike. listen-fire scopes arrivals itself and is unchanged; the embed kit already refuses such a listen at save.
- d6f5bfb: A source that does not parse is refused at its line and column, as data. The Rust checker's refusal carries `loc` (`{ error: { message, loc: { line, col } } }` from the artifact), `RustCheckRefused` has `loc` (absent for a snapshot that does not load), and the engine's `MOVENG_PARSE` from `parsePinned` and `checkPinnedInRust` carries `{ loc }` as its details. It is still a refusal, and its message is unchanged.

## 0.16.0

### Minor Changes

- Release 0.16.0, a new compatibility key: brands, pure host functions in a listen's filter and a wait's `WHERE`, the judge asking the host for their answers, and who acted as a claim in place of `Actor`. The language's changelog (`CHANGELOG.md`) carries the entry and `docs/language/migrating-to-0.16.md` the guide from 0.15.

### Patch Changes

- Updated dependencies
  - @listen-fire/movement-lang@0.16.0
  - @listen-fire/engine-contracts@0.16.0

## 0.15.3

No changes in this release.

## 0.15.2

### Patch Changes

- 430fec9: The engine's artifact carries the deep-recursion fix. A run that goes deeper than the WASM engine's stack holds ends with `CallDepthExceeded` (`MOVENG_CALL_DEPTH`, `stackRanOut: true`, its message saying the engine's stack ran out) where it crashed before, on the engine's own check or, when V8's stack runs out first, by the host. `movement-lang` exports `EngineStackRanOut`, what an engine segment throws for the second. The shadow stack goes from 2 MiB to 3 MiB, so whatever fitted before still does.
  
  A value nested past 3,000 levels is refused as it crosses to the host, by name. This ships in a patch and not under a new compatibility key: the rule about a tightened engine rule does not apply, since the cap refuses only what crashed before.
- 1fa4e60: The `linkedin-research` signature gains an optional `context` input, which is text the caller already has about the person: it guides the search and is never evidence alone. It also gains an optional `activity_text` output, the passages found about the person, each under its source address. Text can arrive alone, with no `activity_summary` and no `activity_confidence`: that means the research could not confirm anything beyond that text. Both are additions, so existing programs check and run as written, and a program that never reads `activity_text` sees what it saw before.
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
  - @listen-fire/engine-contracts@0.15.0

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

- Updated dependencies [0a9e7fd]
- Updated dependencies
  - @listen-fire/engine-contracts@0.14.0
  - @listen-fire/movement-lang@0.14.0

## 0.13.1

### Patch Changes

- 39c037e: A delivery's acknowledgement counts what it brought again: `eventsProcessed` is the arrivals (and any events) the delivery reported, where since 0.13 it was always 0, as modules report arrivals. `@lf/webhook` declares `inbound.redactFields`, so a kept delivery's request drops the query parameters and top-level body fields a sender that cannot sign puts a credential in: `token`, `access_token`, `api_key`, `apikey`, `api_token`, `secret`, `client_secret`, `password`, `signature`. The run still reads the body as it was sent.

## 0.12.13

### Patch Changes

- The command is now `listen-fire`, no longer `lf`: every message, hint, description and handbook page that tells someone what to run names `listen-fire` (for example `listen-fire connect s3_files`, `listen-fire credential add --module webhook <name>`). Module names (`@lf/…`), `lf.yaml`, `.lf/` and `LF_*` variables are unchanged.

## 0.12.12

### Patch Changes

- 06716e7: `lf serve` and `lf serve --doors-only` start with a module that declares `hostLimits` imported, `@lf/mcp` among them. Such a module asks lf's limits door, on serve's own port, before each request to its provider, including while lf describes its connection at startup; serve now answers that door before it opens its session, where it used to wait on the module while the module waited on a door serve did not yet answer, and never became ready.

## 0.12.11

### Patch Changes

- fb8ee71: `lf runs rerun <run-id>` runs a failed run again as the same run's next attempt: with the event (or manual text) it ran on, against the movement as the project holds it now, from the start. `lf runs show` lists every attempt with its status, times, writes and error; the run's status is its latest attempt's. Only a run whose latest attempt failed is rerun: a succeeded, running or parked run is refused by name, so a second rerun after one that succeeded runs nothing. A failed attempt that committed writes before it failed is refused unless `--force`, and the refusal lists those writes. A failed run now keeps the writes it made in its outcome (they used to be dropped when it failed). The store slot adds `runs.rerun`, and a run row may answer `attempt` and `attempts`.

## 0.12.10

### Patch Changes

- 26d988a: An Airtable listen can fire on one field changing, and on it changing to a value: `listen to hiring { base: "app…", table: "tbl…", field: "Stage", becomes: "Interview" } fire …` runs only when a change touched `Stage` and made it `Interview` (it was not `Interview` before). The `Record Change` event names the fields a change touched (`Changed Fields`) and reaches the row as it was through an `Old Record` edge, typed like the table, so `change-[:`Old Record`]->.Stage` is the `Stage` enum. A new Airtable webhook asks for previous cell values; select cells in a delivery read as their choice's name. The engine's listen scope gate (`eventMatchesTriggerScope`) applies `field` over an event's `changedFields` and `becomes` over its payload's `fields` and `previous`.
  
  The checker holds both keys against the table the listen watches. A module declares them with two new listen config formats: `field` (one field of the watched record) and `field-value` (a value of the field the `field` key names, beside exactly one `field` key). A `field` the table lacks is refused, naming the table's fields (`MOV_LISTEN_BAD_CONFIG`); a `becomes` that is not a choice of a select field is refused with a did-you-mean (`MOV_ENUM_UNKNOWN_VALUE`), and one of the wrong type for any other field (text for a number field) is refused (`MOV_LISTEN_BAD_CONFIG`), as is a `becomes` without a `field`. Only configs that could never fire are refused. `lf` applies the same `field` and `becomes` gate as the engine.
  
  A listen config format a checker does not know no longer refuses the catalog. A newer module may declare a format an older core lacks; its key's value is then a plain, unchecked value, and the checker says so once as an Info naming the format (`MOV_LISTEN_BAD_CONFIG`, severity info). `lf`'s manifest reader and the wire schema (`WireListenDeclarations`) keep such a format rather than refusing the manifest. So a module release no longer needs the core released first.
  
  `lf serve` registers Airtable webhooks. A module may declare `subscriptionScopeKeys` in its manifest (`module-kit` states them; Airtable's are `base` and `table`): `lf` then keeps one webhook per credential and scope, the scope being a listen's config values of those keys, and sends it as `scope` on `ensureEventSubscription` and `removeEventSubscription`, as the platform does. Each scoped webhook has its own door, `/api/public/webhook-sync/<provider>/<credential>/<key>` (the key is the scope's values, `appHIRE01.tblCAND01`), its own secret and pull cursor, and is kept in the credential's `webhook_subscriptions` field. A delivery there runs only the listens of that credential and scope; adding or removing a listen on another table registers or removes only that table's webhook. A module that declares no scope keys keeps its one webhook per credential, in the same fields and at the same door as before. A delivery's events are read (`preprocessInbound`, `wakeKeys`) as the user credential its door names, so a pulled source such as Airtable can read its payload feed. The fake Airtable gains a delivery door (`POST /airtable/control/deliver`) that queues a change on every webhook of the base that takes it and pings each one signed as Airtable signs, and its changes may carry previous cell values.
  
  Under `lf`, the event's `Record` and `Old Record` edges are narrowed to the table a movement's signature names, as the platform narrows them: in `function f(change: <hiring-[:`Record Change` WHERE `table` == "tblCAND01"]->>)`, `change-[:`Old Record`]->.Stage` is the Candidates table's `Stage` enum. A listen config key may declare `narrows: { collection, matchField }` (on the wire manifest; `module-kit` states it; Airtable's `base` and `table` do): it is one hop of the address. `lf` walks the address with the module's `edgesFrom` from the connection's root (a connection's entry position consumes the hops it pins), grafts a copy of the event node per address with its edges onto the last hop's collection retargeted at the walked table, and publishes the hop values a listen may name, so a listen's unknown table id is refused with a did-you-mean.
  
  Adapter protocol 2.4: an event subscription a source lets lapse. `ensureEventSubscription` may answer `expiresAt`, and a module may list `refreshEventSubscription` (`{ externalId, scope? }` → `{ expiresAt? }`); `PROTOCOL_MINOR` is 4 in `engine-contracts` and `module-wire` (`lf` and the engine speak 2.0 to 2.4). A module's stated minor is now what it needs its host to speak: its author's declared `protocolMinor`, else 0 — `protocolMinorOf`/`protocol_minor_of`, the module-kit stamping (TypeScript and Rust) and the slot manifests no longer raise it for offered methods, so a module listing `refreshEventSubscription`, a `.watch` or `work.enqueueIfAbsent` states 0 and an older host still reads it; `minorIntroducing`/`minor_introducing` name the minor that introduced a method a host requires. `lf` keeps each webhook's expiry with its registration and queues a `refresh_subscription` work row a day before it (halfway there for a lifetime under two days), which `lf serve` runs on its tick and `lf drain` takes, the wake slot told when it is due. A refresh that fails is printed once and tried again in 15 minutes; a webhook found lapsed is removed, registered anew and its pull cursor reset; one kept with no expiry is refreshed at once to learn it. Airtable answers its webhook's `expirationTime` as `expiresAt` from registering and refreshing, and lists `refreshEventSubscription`. The fake Airtable gains a clock (`POST /airtable/control/advance-clock { ms }`): a webhook past its expiry is pinged no more and cannot be refreshed. A webhook `lf serve` replaces because its events or door changed has its pull cursor reset too.
- d4302ff: A field read off a name bound to a walk reads each record the walk landed on, as the walk read in place does: after `row = change-[:Record]->`, `"${row.Stage}"` is the Stage, where it read as empty (`change-[:Record]->.Stage` already read it). This holds for any walk bound to a name, not only one from the event: a field read off a list of records reads each record's field. A read off a list holding anything else is unchanged.
- 56fb1c7: `lf credential add` for a plugin module (`--module @lf/jev`) prints how a movement calls its plugins (``import { `@lf/jev` as jev } from plugins``) instead of an adapter's `connect … using …`, which does not apply to a plugin.
- 8d4a1e2: The routing rule for an inbound event is public in `public/inbound`, beside `eventMatchesTriggerScope`: `listenHearsCredential(listened, delivered)` (a listen whose construction names a credential hears only that credential's deliveries; a listen that names none, or a delivery addressed to the module's install, hears or reaches every one), and `listenerHearsDelivery(listener, { adapterType, credentialName?, event })`, the whole rule for one listen. It is the rule `lf` and the hosted product route by; a shared table of cases (`packages/engine-contracts/conformance/listen-hears.json`) holds the TypeScript and `lf`'s Rust to it.
- 2a5e666: A describe may mark a field `pinned: true`: a read of that type must pin the field in its `WHERE` with `==` (to a literal or a name in scope, among the `WHERE`'s `AND`-joined conditions, in a `WHERE` that calls no function and tests no `EXISTS`), because the source takes it as an argument of the read. `lf check` refuses a read that does not (`MOV_HOP_PIN_REQUIRED`), naming the fields and the form to write. Both catalog builders carry it as the position's `pinnedProperties`. Writes are unaffected, and no module set the flag before `@lf/mcp` did, so every program that checked before checks the same unless it reads an MCP tool without its required arguments, which failed at run.
- 783d349: `lf` reads a file a module owns (a Gmail attachment, a Drive file) for an extraction or `File.read`: it fetches the bytes through the owning module's `resolveFileRef`, as a write that files the same attachment elsewhere already did, then reads the PDF's text layer (or asks the ocr slot) as for a stored file. Before, the run warned `MOVENG_FILE_BYTES_UNAVAILABLE` ("a file 'gmail' owns is not read by lf yet") and the extraction saw nothing.
- 0215c37: `lf` describes a module once per position a program constructs it with, and sends that position on every call of the connection, so an Airtable base's tables are typed and checked under `lf`. A module's manifest may declare `positionArgs` (`module-kit` states them from the module's manifest); the fake Airtable's Companies table gains select fields with choices. The checker holds each text literal of a list written into a list of enum (an Airtable multiple select) against the enum, and a WHERE written inside a parameter's type (`<crm-[c:Companies WHERE c.Stage == "Lost"]->>`) against the enum of the field it compares, as it already did a single literal and a WHERE in a body (`MOV_ENUM_UNKNOWN_VALUE`). A listen on a positioned connection is polled in its position (the call's `settings`) under a checkpoint of its own.
- a6b6686: A listen can declare what its events are, as a node the program declares: `listen to stripe { payload: <Payment> } fire f`, for a module whose listen-config key has the new catalog format `type` (`@lf/webhook`'s `payload`). The movement it fires is checked against that node field by field, and reads in its body are checked against it. Under `lf`, an event whose payload does not fit the node fires nothing, and a delivery none of whose listens it fits is answered 400 `payload_mismatch`, naming the fields. The engine holds a parameter typed by a declared node as the event's payload, so `e.amount` reads the body. Additive: it accepts only text refused before.
  
  Under `lf`, a `payload:` node imported from another movement file (`import { Payment } from "types"`) now gates deliveries the way one declared in the same file does; before, such a listen took any body.
- 712da02: The checker compares every value handed to a plugin with the type the plugin declares for it, by position, in a settings record and in a `through` stage alike. A plain value of another type (`fetchUrl(5)`, `jev.score(x, 5)`, a text where a list is taken), which passed silently, is now a `MOV_CALL_ARG_TYPE` warning. It stays a warning for every 0.12 pin, since those releases admitted it and a plugin may have coerced it; refusing it waits for the next compatibility key (0.13). A text written in place against a plugin's option set is judged as that option: one naming no option is refused with `MOV_ENUM_UNKNOWN_VALUE`, as it already is for a function's parameter.
- ae2629b: A plugin's plain value reaches the program in the type the plugin declares: a number as a number, a boolean as a boolean, a list as a list, answered under `data.value` (a text output may still answer its text). Before, every value but a file arrived as text. A text that spells a declared number or boolean (`"0.8"`, `"true"`) is read as one. Any other value outside the declared type is bound as the 0.12 releases bound it (its text, or a file output's `data.value`) and the run carries a `MOVENG_PLUGIN_WARNING` naming the plugin and what it handed back; failing the call waits for the next compatibility key (0.13).
- 72546f6: `lf` says when a polled listen's first poll sets its mark and fires nothing, as Gmail's does: `gmail: inbox:invoice armed; it fires on changes from now` (under `lf serve` and `lf drain` as an `lf:` line). Before, nothing was printed until the first run, so a live listen looked like a dead one.
- 26c08cc: `lf runs show --json` says when a run finished (`finishedAt`, beside `startedAt`; `null` while it runs or is parked) and lists its writes (`writeRecords`): each one's target (adapter, record type, record id), action (`create`, `update`, `delete`, `link`, …), whether it was committed, and the values it set, capped at 2 KiB each and the first 100 writes. `lf runs --json` shows `finishedAt` too. A run's `writes` now counts every entry into it: after a resume it was only the resumed entry's. The human output still prints counts. A store module may answer `finishedAt` on a run row; it is optional, as is `writeRecords` in a run's outcome.
- c55a2b1: A run's trace names how each model call was asked: an extraction's entry and an `ai()` call's entry carry the `tier` written (`null` for none), the `model` and its `effort`. The tiers share one model and differ in effort, so `quick` and `careful` looked identical in a trace. The TypeScript shim reads both members, and still reads an entry from an artifact that names neither.
- f2ebc20: A write to the movement's event parameter (`write company { … }` in `function onboard(company: <crm-[:Company]->>)`) updates the record the event fired on, through the module's `updateRecord`, as a write to a traversal alias does; `delete company` deletes it. It checked clean before but failed every run (`MOVENG_RUNTIME: 'company' is the movement parameter (the event position) …`), under `lf` and the embedded host alike. The event must name its record (an id and an event type the module lists), else the run says it has no stable record to update.

## 0.12.9

### Patch Changes

- 510d923: `lf connect` sets up an OAuth app only when it is needed: a module whose users may also sign in otherwise (a token: `@lf/attio`'s `attio_token`, `@lf/mcp`'s `mcp_token`) is asked whether to (no by default), and `--yes` sets none up unless `--oauth-authorize-url`/`--oauth-token-url` are given. Adding that module's OAuth credential without an app is refused, naming how to set one up.
- 783f329: `lf` describes an adapter once per connection: each credential bound to the module that the movement files import is asked `listEntryPoints` and `describe` as itself (one bound but never imported is not asked), and each connection is typed by its own answer, as the hosted product types it. Before, every connection of a module was typed by the first credential's answer, so a call another connection's schema allowed could pass `lf check`.
- f15adc8: Under `lf`, two connections of one module (`a = connect attio using AttioA`, `b = connect attio using AttioB`) no longer share inbound events. A delivery to a connection's door (`/api/public/webhook-sync/<provider>/<credential>`, `/hooks/<external>/<credential>`) runs only the listens whose construction names that credential, and listens whose construction names none. A delivery to the module's own install still reaches every listen. `lf serve` registers a webhook per connection, as that connection's credential, for that connection's listens' events; a credential no listen uses has its webhook removed. A polled listen polls as its own connection's credential. A queued event row from before this release reaches every listen, as it did.

## 0.12.8

### Patch Changes

- 7cd7476: Adapter protocol 2.3: a polled source labels each event with its kind (`eventType`), as a pushed event is, and `lf` narrows a polled listen's `events` by it. A poll event with no label (a module older than 2.3) still reaches the listen that polled it, and `lf` says so once per module per process. `PROTOCOL_MINOR` is 3; 2.3 is a rule for sources and a host behaviour, so no module states it. A poll's `movementId` is the listen's pipeline, `listen:<file>:<movement>`. `LF_SECRET__<ENTRY>__MODULE=<module>` makes an entry from the environment that module's install, as `module:` does in the secrets file.

## 0.12.7

### Patch Changes

- 7b8a778: A hop whose WHERE pins a type's discriminant with a literal (`` `listName` == "Master Deals List" `` on an Affinity record's `List Entries`) lands on the member that value picks, taken from the write shape's `discriminated` variants the catalog already carries. The checker types the hop's body and the WHERE's other conjuncts by that member, and the engine drops a landed record of another member before reading its fields. A host's own narrowing (`refinements` / `selectedMembers`) answers first, as before.
- 216a7a4: A module served by `serve-module` keeps a run's read memo and call ceiling, as it does in process. Each call is answered inside the run scope its `cacheScopeId` names: the calls of one run share it, two runs never do, and a call under `<none>` or `<slot>` (a host's own reads, a slot's calls) is answered outside any run.
  
  - The protocol has no message that says a run has ended. A scope is let go after 10 minutes with no call, or when the process keeps 64 and another run arrives (the least recently used goes).
  - The run scope (the read memo and the call ceiling) moved from the engine to `@listen-fire/module-runtime`, which the kit and the engine both stand on. The engine's segment opens it around every in-process adapter call as before; its exports are unchanged.
  - Under `lf`, the Affinity module's `AFFINITY_MAX_CALLS_PER_RUN` now counts, per adapter instance per run segment, as it does in process.
  - `serve-module` says so on stderr, once at start, when the process holds more than one copy of `module-runtime`'s run scope: a module on a different copy than the kit's would silently have no run cache or call ceiling.

## 0.12.6

### Patch Changes

- Adapter protocol 2.N: a module states the protocol minor it uses (`protocolMinor` on its manifest), and lf and the engine speak 2.0–2.2 and refuse a module outside that range by name. lf checks a slot module's protocol at start, so a slot module must answer `manifest` before anything else.
