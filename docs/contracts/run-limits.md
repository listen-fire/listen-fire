# Run limits

What keeps a movement someone else wrote from harming the host that runs it. An embedder can let its customers write movements; these are the bounds it relies on.

- Every limit is set by the host, per segment, with a safe default.
- Exceeding one ends the segment with a coded error (`MovementEngineError`, code below).
- Nothing in the movement can forgive or catch a limit error: a collection op's `onError` passes it through.
- No limit changes what a movement means. A movement under its limits runs exactly as before.

## The limits

| limit | kept by | default | the host sets it with | code when exceeded |
|---|---|---|---|---|
| Steps: statements run plus expressions evaluated, per segment | engine | 10,000,000 | `limits.maxSteps` (TypeScript: `RunInput.limits`) | `MOVENG_LIMIT_STEPS` |
| One text's size, in UTF-8 bytes | engine | 16 MiB | `limits.maxTextBytes` | `MOVENG_LIMIT_TEXT_SIZE` |
| One list's members, or one map's keys | engine | 1,000,000 | `limits.maxCollectionItems` | `MOVENG_LIMIT_COLLECTION_SIZE` |
| The segment's result, as JSON text | engine | 64 MiB | `limits.maxResultBytes` | `MOVENG_LIMIT_RESULT_SIZE` |
| Call depth: named calls nested in one run | engine | 32 | `maxCallDepth` | `CallDepthExceeded` (listen-fire prints `MOVENG_CALL_DEPTH`) |
| Wall clock per segment, waits included | run host | 900 s | `MOVEMENT_MAX_SEGMENT_SECONDS` (TypeScript: also `RunInput.maxSegmentSeconds`) | `MOVENG_LIMIT_WALL_CLOCK` |
| Cost per run: model calls and priced plugins | engine and run host | no cap | `spend.capMicrodollars` (listen-fire: `maxRunCostUsd` in lf.yaml) | `RunCostCapExceeded` (the flow suspends where the host can park it) |
| Requests to outside systems per run, across its waits | run host | 10,000 | listen-fire: `maxRunRequests` in lf.yaml | `RunRequestLimitExceeded` |
| One answer from a module, in bytes | run host | 16 MiB | listen-fire: `maxAnswerBytes` in lf.yaml | `ModuleAnswerTooLarge` |
| A walk a module cut at its own ceiling | engine | none stated: the walk's `LIMIT` | `LIMIT` in the program; the module's ceiling setting | `MOVENG_WALK_CUT` |

```ts
type SegmentLimits = {          // on the segment's input, beside maxCallDepth
  maxSteps?: number;            // whole and positive; absent: the default
  maxTextBytes?: number;
  maxCollectionItems?: number;
  maxResultBytes?: number;
};
```

listen-fire and the TypeScript host read each engine limit from the environment, as they read the call depth: `MOVEMENT_MAX_STEPS`, `MOVEMENT_MAX_TEXT_BYTES`, `MOVEMENT_MAX_COLLECTION_ITEMS`, `MOVEMENT_MAX_RESULT_BYTES`. A value that is set but is not a positive whole number refuses the run; it is never read as no limit. On the TypeScript host a run's own `limits` override the environment's, one limit at a time.

The wall clock per segment is also read by the collector of stored files, which waits at least twice that long, plus the call time limit, before it deletes a file it has marked. The database does not record when a segment began, so every process on one database must run with the same `MOVEMENT_MAX_SEGMENT_SECONDS` ([module files](module-files.md#cleaning-up)).

## Requests to outside systems

One run may make `maxRunRequests` requests to outside systems (default 10,000, set in `lf.yaml`). The count is of requests, not of calls to modules: a call that reads three fields of a record is one request, and a call that sends ten is ten. A value that cannot be read fails `listen-fire` when it starts, naming the setting; it is never replaced by the default. The variable `REMOTE_ADAPTER_MAX_CALLS_PER_RUN`, which set the old limit of calls to modules, is retired: a host that still sets it refuses every run, naming it.

What counts as a request:

- A call to an adapter or plugin served by a Node module counts what the module states in its answer (`requests`), or 1 when it states nothing. The count is taken on the module's word.
- A walk over a module that streams, in a block's head or inside an expression, asks the module one page at a time. A module that states no request count is counted one request per call, so such a walk counts one request per page.
- A WebAssembly module's web requests are counted by the host, one by one, whether or not the module declares `hostLimits`.
- The host's read of a file link counts 1.
- A token refresh the host sends counts 1. It is not held to the module's own limits.
- A `fire`'s file fetches count, one each.

What does not count:

- Calls to a model, the judge, and text read from scans. The run's cost limit prices those.
- The requests of a module that fills a role (the limiter, the store and the rest).
- Calls outside a run, such as a listen listing its earlier hops.

How the limit behaves:

- The count is kept across a wait. It is saved when each stretch of a run ends. A crash between the end of a stretch and its save can count that stretch twice, and a stretch that is cancelled loses its count.
- A run that reaches the limit fails with `RunRequestLimitExceeded`. It does not wait or park, as the cost limit does: run it again.
- The run's request count and its spend are saved separately: a failure to save one does not skip the other.
- With several calls in flight a run can pass the limit by what those calls state, because each call is counted when it answers.
- The embed host and the fragment API have no request limit in 0.18.

## Answers and walks a module cuts

- One answer from a module is refused above `maxAnswerBytes` (default 16 MiB, in `lf.yaml`) with `ModuleAnswerTooLarge`. It holds for the adapter and plugin calls a run makes. It does not hold for the calls of a store or other role module, or for the bytes of a file. A write whose answer is past the limit after the request was sent is reported as one that may have been applied.
- A walk's kept records count against `maxCollectionItems` while it fetches, as one count for the walk statement across its start records and hops. The walk fails when it passes the limit, and the page that crossed it has already been fetched.
- A module may say its list was cut at its own ceiling (`more` on the last page of `iterateRelatedPage`, [the adapter protocol](adapter-protocol.md#paging)). Such a walk passes only with a `LIMIT` that is met in an order the module itself applies, and otherwise fails with `MOVENG_WALK_CUT`, saying how to narrow it. For a list the module cut, the records come back in the module's own order; for a whole list, the engine's order applies. `listen-fire check` warns of a hop over such an edge with no `LIMIT` within the ceiling, or with an `ORDER BY` the module does not apply (`MOV_WALK_CEILING`).
- A walk inside an expression, or an `EXISTS`, reads through the paged call when the module offers one, so it fails the same way. An `EXISTS` stops reading at the first record that holds, and is then true whatever the module cut. Over a cut list, an `EXISTS` hop with no `ORDER BY` and no `LIMIT` of its own fails only when no record it read holds; a hop with either decides at once, as a walk does, and fails unless it has no `WHERE`, states a `LIMIT` that is met, and the module applied its order. The records its hops keep for the next hop count against `maxCollectionItems` as a walk's do. A module that offers only `getRelated` cannot say it cut, and its walks are not checked.
- The engine's own limit of 10,000 pages for one walk has no override yet.

## Provider limits

Separate from the bounds above: what keeps a host's calls to modules and models inside what the provider allows. These never fail a run. They make a call wait.

- A module declares its provider's limits in its manifest (`limits`: at most `calls` per `per`, at most `concurrent` at once, counted per credential, module, install or team). See [the adapter protocol](adapter-protocol.md#kinds-settings-spend-and-the-hosts-models).
- An answer's `retryAfter` (seconds) holds every later call made as that credential (or install) until then, for 1 to 120 seconds ([how a named wait is read](adapter-protocol.md#kinds-settings-spend-and-the-hosts-models)).
- The host keeps them through its limiter slot, not the engine ([the limiter slot's wire](limiter-slot.md)). listen-fire's default, `limiter=@builtin/memory`, counts in one process; a shared limiter is a module filling the slot.
- A refused call waits in the host's process, holding its segment's place. The segment's wall clock still runs, so a long wait can end the segment with `MOVENG_LIMIT_WALL_CLOCK`.
- A module that runs as a WebAssembly component and declares `hostLimits` has each of its web requests counted against its limits, not each call. Three settings, read from the environment when `listen-fire` starts, bound that. A value that is not a positive whole number stops `listen-fire` before it starts, and names the variable.
  - `LF_MODULE_REQUEST_WAIT_MS` (default 120000): the longest one request waits for a place. A request that cannot get a place within it fails with `connection-limit-reached`.
  - `LF_MODULE_REQUESTS_ASKING` (default 8): how many requests of one call ask the limiter at once. The others wait for one of those.
  - `LF_MODULE_DECLARED_LIMITS` (default 16): the most limits one module may declare. A module that declares more is refused when it starts.
- The role settings are listed below, read from the environment when the `listen-fire` command starts and by no other entry (the fragment API and a test harness run on the defaults). A value that is not a positive whole number stops `listen-fire` before it starts, and names the variable.
  - `LF_ROLE_OCR_DEADLINE_MS` (default 600000): how long one call to an installed OCR module may take.
  - `LF_ROLE_WAKE_DEADLINE_MS` (default 30000): how long one call to an installed wake module may take.
  - `LF_ROLE_FILES_DEADLINE_MS` (default 120000): how long one call to an installed files module may take.
  - `LF_ROLE_FILE_MAX_BYTES` (default 16777216): the most bytes of one file the host sends an installed role module. An installed OCR module's answer is held to the same cap as base64 plus 64 KiB; a longer one fails the read as `ROLE_ANSWER_TOO_LARGE`. A module that fills the limiter, models, judge, ocr, files or wake role and runs as a Node process ([A Node module](module-lock.md#a-node-module)) is held to the same limit, and its answer is read only up to it.
  - `LF_ROLE_OCR_CALLS_IN_FLIGHT` and `LF_ROLE_FILES_CALLS_IN_FLIGHT` (default 8 each): the most calls one kept copy of an installed scans (OCR) module, or files module, runs at once. These two roles carry file bytes, and a 16 MiB file is about 70 MB inside a module. A call past the bound waits its turn, and its time limit counts from when it was sent. A call that waited out its whole limit leaves the queue at that moment, even while every place is still held: it fails without the module being asked, and says `the call waited its turn at the module and the time ran out (Ns): it was not sent to the module`. A call whose caller has gone leaves the queue the next time a call is sent or a waiting call's limit passes, and one that waited part of its limit runs for the time left. When the kept copy stops or fails, the calls still waiting are told they were not sent, and why the copy stopped. A call that was never sent costs nothing, and a file put that was never sent forgets its row and says nothing was stored.
  - `LF_ROLE_OCR_CALLS_WAITING` and `LF_ROLE_FILES_CALLS_WAITING` (default 32 each): the most calls that may wait for a place on one loaded instance of an installed scans (OCR) module, or files module (an old instance being replaced has its own count). Each waiting call holds its envelope, up to the file cap, so 32 is about half a gigabyte at worst. A call that arrives with that many already waiting is refused at once and never sent to the module, saying `the module is busy: N calls are running and M are waiting, the most that may wait; this call was not sent to it`. A value that is not a positive whole number stops the start, naming the variable.
  - `LF_ROLE_MODELS_CALLS_WAITING`, `LF_ROLE_JUDGE_CALLS_WAITING`, `LF_ROLE_LIMITER_CALLS_WAITING` and `LF_ROLE_WAKE_CALLS_WAITING` (no bound by default): the same bound for the other roles, where nothing waits unless the operator also sets a bound on calls at once.
  - `LF_ROLE_MODELS_CALLS_IN_FLIGHT`, `LF_ROLE_JUDGE_CALLS_IN_FLIGHT`, `LF_ROLE_LIMITER_CALLS_IN_FLIGHT` and `LF_ROLE_WAKE_CALLS_IN_FLIGHT` (no bound by default): the same bound for the other roles, which carry small values and have none unless the operator sets one.
- Model requests: the models modules (`models=@lf/anthropic`, `models=@lf/openai`, `models=@lf/gemini`) declare 8 in flight at once for each credential.

## How each is kept

- **Steps are the CPU bound.** The engine reads no clock (it runs as WASM, and must stay deterministic), so it counts work instead: one step per statement, one per expression evaluated. Members of a collection op are expressions, so a loop over a list pays per member.
- **The wall clock is the host's.** The engine hands control back to its host at every statement (the cancel gate asks the host). So the host checks its deadline between requests, and the step budget bounds the work between two of them. Past the deadline the host feeds the engine nothing more, and no write is cut off half-sent; then the segment fails.
  - listen-fire: what is still in flight gets a five-second grace to finish. After the grace, a read or a model call still waiting is dropped, and a write to an external system (a record created, updated, deleted, linked or unlinked, or an event subscription changed) is waited for to its end.
  - The TypeScript host: the requests already at the host finish first.
- **Sizes are checked on every value an expression produces.** A value is checked for its own size, not its members' (each member was checked when it was produced). So a text doubled in a loop fails as soon as it passes the limit.
- **The result size is checked once, as the segment ends.** It replaces the result with the limit error; the cost lines still go back, because that money is spent.
- **Call depth is the one limit a call has to reach.** Named calls nest, wherever they are written: as a statement, inside an expression, in a condition, through a closure, a `map`, an `all` or a `race`, or in a walk's body.
  - Stack does not end a run first. The native engine runs on more stack as the calls nest, so `listen-fire` reaches the limit at any setting, on any program, on a release or a debug build.
  - The WASM engine has a fixed stack, and no way to add to it. So it can end a run short of the limit, with the same `CallDepthExceeded` and a message saying its stack ran out (`stackRanOut` on the error). Its stack is 3.25 MiB. It holds 259 calls of a plain recursion and 5 of one that nests its next call 120 levels into an expression (measured 2026-12-11); a limit it holds, it keeps. It checks at every statement and call, and stops with 1 MiB left, more than any one statement takes (at most 587 KiB across every form of nesting tried at the parser's limit, measured 2026-12-11). V8's own stack can run out first, deepest in a value or a parse: the host then ends the run with the same error, naming no calls, and what the run had done is not reported with it. A genuine crash of the engine stays its host's error for a crashed engine.
  - **Setting it costs memory and time, and a host should size it knowing that.** Each open call holds its frames, so the limit bounds that memory: about 90 KiB a call on a release build (920 MiB at a limit of 10,000 on a plain recursion, measured 2026-11-04). Through a `map` or an `all` each flow keeps a copy of the calls above it, so memory grows with the square of the depth (1.2 GiB at 3,000). Nothing else bounds it, so a limit too high for the machine runs it out of memory; the operating system ends the process then, not the engine.
  - Each host answer polls every open call again, so a run's time grows with the square of its depth: a second to reach 300, three to 1,000, forty to 3,000, twelve minutes to 10,000 (release build, on the machine this was measured on). Far enough up, the wall clock ends the run first, with its own code.
- **A value crosses to its host only up to 3,000 levels of nesting.** A value handed to a host call deeper than that ends the segment with `MOVENG_RUNTIME`; one returned is recorded as a value it could not write, and the run completes. Written out, a value is a tree of JSON, and what reads and writes one recurses where nothing can ask for more stack. `listen-fire` carries a value all the way to that cap. The WASM engine holds about 2,600 levels on Node's default stack, and deeper than that V8's stack runs out, which ends the run with `CallDepthExceeded` as above. Inside a segment a value can nest as deep as its size limits allow, on the WASM engine as deep as that stack allows. The native engine walks a value of any depth on more stack as it goes, whatever the walk is for: letting it go, writing it as text, comparing it, searching it for files or records, parking it.

## The cost cap is the same on every host

- The engine holds the run's spend account (prior spend, plus this segment's charges).
- Every priced host call is handed the remaining budget, and reports what it spent.
- A model call (`extract` and `extractOne`, the identity judge) and a priced plugin are refused by the engine itself once the run has spent its cap. The host is never asked. Before this release a model call relied on the host refusing past its budget, so a host that ignored the budget could overspend.
- A call already under way can overshoot the cap by what that one call costs. The next priced call is refused.
- A module call is priced only by what the module reports it spent (`ctx.spend.charge`, carried back as its answer's `cost`). The host charges that to the run, whether the call succeeded or failed. The cap sees it once the segment the call ran in ends, so a module's spend can overshoot within one segment. A module that reports nothing is not counted.

## A movement reaches the network only through modules

Reviewed for this release:

- **The engine makes no request of its own.** It has no network code: everything it needs it asks its host for, by family (adapters, llm, files, park, trace, clock, ids, check, log, lookup, locks, control).
- **No family takes a URL from the movement.** Adapter calls go to the module the movement connected. Model calls go to the host's configured provider. Plugins go to the plugin's module.
- **A file's bytes are fetched only from a URL a module gave.** A file value names its owner module and handle; listen-fire asks that module to resolve it, and fetches the URL the module answered. A movement can forge a file value, but only the named module decides what is fetched.
- **A stored document is read only inside the project's own folder.** A handle with `..` or an empty part is refused, and a handle outside the team's folder is not this project's.
- **listen-fire's other outbound requests are the host's, not the movement's:** a credential's token refresh, a provider's OAuth exchange, the model provider.

## Measured peaks, and why the defaults stand

Measured 2026-10-18 by instrumenting the engine (a counter beside each check, not kept): every program the repository's tests run on the Rust engine. That is the Rust crates' tests (the oracle and frozen programs, listen-fire, the embedding example), the TypeScript engine package's tests and the platform's `movement_engine` tests (both on the WASM build), 3,378 + 743 + 721 tests. The listen-fire examples were not run: they need a live external system.

| limit | highest observed in one segment | default | default over peak |
|---|---|---|---|
| Steps | 198 | 10,000,000 | about 50,000 times |
| One text | 902 bytes | 16 MiB | about 18,000 times |
| One list or map | 5 members | 1,000,000 | about 200,000 times |
| Result as JSON | 34,396 bytes | 64 MiB | about 2,000 times |
| Wall clock | not measured (the tests run in milliseconds) | 900 s | not applicable |

- The defaults are kept. The corpus is small test programs, so its peaks say only that no repository program comes near a limit.
- Setting each default 10 to 100 times over these peaks would put steps near 20,000 and a list near 500, below ordinary real work (a loop over a few thousand records). A limit that low would refuse legitimate movements.
- A default should be tightened from production runs (the largest real segments), not from tests. Until there are such runs, the defaults stay generous: they stop a runaway, and never a real workload.

## Not covered

- **Memory as a whole.** The size limits bound each value, not their sum. A movement could still hold many values each under the limits; the step budget bounds how many it can build. Open calls take memory too; the call depth bounds those.
- **One step's own work.** A single step can still do work proportional to its input (sorting a list of a million). The collection limit bounds that input.
