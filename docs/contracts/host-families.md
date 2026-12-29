# The host families

Version: 3

The movement engine runs a program. Everything outside the program goes through one interface the caller hands it, `EngineHost` (`packages/movement-engine/services/movement_engine/host.ts`): adapters, model calls, parking, cancellation, files, write locks, the trace, the clock and fresh ids. The engine imports none of these itself. This document is that interface and the four entry points into the engine. How lf-platform's hosts serve it, and the engine's own notes, are in lf-platform, `docs/engine-host.md`. The data shapes are in the `engine-contracts` package (`packages/engine-contracts/`).

This document is the host contract, frozen as JSON. Every host call is one request and one awaited answer, each plain JSON: no callback, live object, `Date`, stream or shared array crosses, and instants are ISO 8601 strings. An embedder in another language or process serves exactly these shapes.

Every call is made inside a segment. Each `segment.open` opens exactly one segment and answers its id; every other call names that id as `segmentId`. The host maps the segment to the run and the team it was opened for, so no request repeats the team. Every `segment.open` carries the version of this contract the engine speaks (`hostFamiliesVersion`), and a host refuses a version it does not serve (see [Versions](#versions)).

Two tests hold the contract to this document (lf-platform's, `apps/api/src/services/movement_engine/__test__/seam_guard.unit.test.ts`):

- **The import rules.** An engine file that starts importing host code fails.
- **The round trip.** Every method of every family is wrapped in a JSON round trip (each request and answer serialised and parsed, anything JSON cannot carry refused by path), and representative programs reach every method. The set of methods is the manifest `HOST_FAMILIES` (`packages/engine-contracts/host_families.ts`), which the compiler holds equal to `EngineHost` (`host.ts`), and which the test holds equal to the method headings below. A third test holds `HOST_FAMILIES_VERSION` (`packages/engine-contracts/versions.ts`) equal to the version at the top of this document.

## Versions

- **The version is an integer**, stated at the top of this document and held by `HOST_FAMILIES_VERSION`. This release serves version 3 only ([the index](README.md) lists what each release supports and deprecates).
- **On the wire:** every `segment.open` request carries `hostFamiliesVersion`. A host refuses an open whose version it does not serve, or that names none, before it opens anything. The refusal is a thrown failure whose message names the contract, the version it was handed and the versions it serves: `segment.open carries host families version 2, which this host does not serve (supported: 3)`. The entry fails before any statement runs.
- **What bumps it:** a change in meaning. A method removed or renamed, a field whose meaning changed, a required field added to a request, or an answer reshaped. An optional request field a host may ignore, or a new optional family, keeps the version.
- **A required family is part of the version.** Adding one bumps it, as any required addition does. A host that lacks a required method is refused by the engine before `segment.open`, with a message naming each missing method (`the host does not serve clock.now, ids.mint, which host families version 3 requires (the clock, ids families); no segment was opened`). The engine checks every method of every family the manifest does not mark optional.
- **How a break lands:** the engine sends the new version; a host that serves both branches on it at the point of difference. It is never a second host interface.

## Conventions

The shapes are TypeScript-ish. These rules apply to every one of them.

- **The segment.** Every request but `segment.open`'s carries `segmentId: string`, the id `segment.open` answered. A method with nothing else to say takes `{ segmentId }` alone. A call the host answers from what the segment is for (its team, its instances: `adapters.*`, `park.wake`, `park.bindings.*`) is refused when the segment is not open, never opened or already closed: `adapters.call` answers an `adapter_error`, the others throw, and the message names the segment. Closing a segment twice is not refused (see `segment.close`).
- **Optional fields.** `x?: T` means the field may be absent. An absent field and one that is `undefined` are the same; a host never sends `null` for an absent optional field unless the type says `| null`.
- **`unknown`.** Any JSON value, opaque to the receiver: carried, never interpreted.
- **Numbers.** Finite. Money is integer microdollars.
- **Instants.** ISO 8601 strings with an offset (`2026-10-07T09:00:00.000Z`).
- **Answers.** Every method answers a promise. A method shown answering `void` answers nothing (JSON `null` over a wire).
- **Failure.** A method fails one of two ways.
  - **As data**, in the answer: only `adapters.call` (an `error` variant) and the priced calls (a `budget` refusal). The engine branches on these.
  - **By throwing.** Over a wire, a thrown failure travels as an error envelope (below). The engine fails the statement with the message, exactly as it fails one on its own error, so a remote host may throw a plain error with the same message. The engine branches on the class of three thrown failures (`movement_engine/errors.ts`), and a host that means one of them throws it under that class:
    - **`RunCancelledSignal`:** the run was cancelled by request. The cancel gate (`control.cancel.cancelled`) throws it. The engine stops the run and reports it cancelled; the writes already made stand.
    - **`RunLeaseLost`:** the segment no longer holds the run, so another instance may. The cancel gate throws it, as does a park the lease fence refused. The engine stops the run and records or settles nothing.
    - **`MovementEngineError`, with its `code`:** the engine's own failure (`MOVENG_RUNTIME`, `MOVENG_NOT_FOUND`, …). The run fails as though the engine had raised it, under that code, which the caller reads.
    - The first two are control flow, not failures: no collection op's `onError` forgives either. Every other class is a plain failure.

  **The error envelope.** A thrown failure as JSON, wherever one crosses as data (a host over a wire, a conformance recording):

  ```ts
  interface ThrownError {
    class: string;      // the thrown class's name (`RunLeaseLost`); `Error` for a plain one
    code?: string;      // a `MovementEngineError`'s code; absent otherwise
    message: string;    // the thrown message; a `MovementEngineError`'s may lead with its `CODE: `, which a reader drops when it rebuilds one
  }
  ```

  A reader rebuilds the three classes above as themselves and any other as a plain error under the recorded name.
- **Retries.** The engine never retries a failed host call (it asks `llm.extractCall.call` once more for an extraction reply it cannot read). A host that retries does so inside the call, and only where this document says the call is idempotent.

## Shared shapes

```ts
type TeamId = string;            // the tenant: an opaque id the host mints (`TenantId` in `engine-contracts`)
type LanguageVersion = string;   // the movement's pin: the toolchain release it was written against ('0.12.0')

// Priced calls
interface Budget { remainingMicrodollars: number | null }   // null: no cap
interface CostLine { source: string; microdollars: number } // source is `kind:name`, e.g. `model:claude-sonnet-5`
type Priced<I> = I & { budget: Budget };
type Costed<O> = O & { cost?: CostLine[] };                  // absent: spent nothing
type BudgetRefusal = Costed<{ error: HostCallError & { kind: 'budget' } }>;
type FailedPricedCall = Costed<{ error: HostCallError }>;         // a call that failed after it was billed
type PricedAnswer<O> = Costed<O> | BudgetRefusal | FailedPricedCall;

// Failures as data
interface HostCallError {
  kind: 'call_ceiling' | 'request_limit' | 'adapter_error' | 'budget';
  message: string;
  name?: string;            // the failure's own class name on the host (`SlackApiError`); absent for a plain Error
  detail?: HostErrorDetail;
}
interface HostErrorDetail {
  status?: number;          // the HTTP status the remote answered
  code?: string;            // the module's error code (`write_not_applied`)
  refusal?: {               // present when the module refused a write with a kind (adapter protocol, `write_not_applied`)
    kind: string;           // the module's kind: non empty text
    message: string;        // the module's own sentence, not the host's wrapped one
    fields: Record<string, unknown>;   // an object: as the module sent them, `{}` when it sent none
  };
}

// A file, as a descriptor: never the bytes
interface FileRef {
  __brand: 'FileRef';
  name?: string;
  contentType?: string;
  size?: number;
  source?:
    | { adapterType: string; credentialId?: string; constructionArgs?: Record<string, string>; handle: string }
    | { store: 'document'; objectUri: string }
    | { ownerAdapterType: string; handle: string };   // an earlier spelling, read from old parks only
  url?: string | null;
}

// The event a run fired on (translation_graph/triggers/types.ts)
interface TriggerEvent {
  pipelineInputId: string;
  adapterType: string;
  triggerType: 'snapshot' | 'poll' | 'changes-feed' | 'webhook' | 'mutation' | 'extraction';
  payload: unknown;
  objectType?: string;
  triggerEntryId?: string;
  changeType?: 'create' | 'update' | 'delete';
  actor?: { type: 'user' | 'api-token' | 'system'; id: string | null };   // who acted, as the producing system asserts it; the opaque principal reference comes later
  snapshotRunId?: string;
  snapshotComplete?: boolean;
  recordId?: string;
  externalRecordRef?: { adapterType: string; externalId: string; recordType?: string };  // the source system's id for the record
  rootRecordType?: string;
  changedFields?: string[];
  idempotencyKey?: string;
  occurredAt?: string;
}

// A parked flow's whole state (`ParkedScopeState` in `engine-contracts`), opaque to the host
interface ParkedScopeState { version: 1; address: string; bindingName: string | null; scopeChain: unknown[]; /* … */ }
```

`ParkedScopeState` ([`park-state.md`](park-state.md)) and `MovementTraceEntry` (`movement_engine/expression.ts`) are engine-defined JSON. A host stores them and hands them back byte for byte; it never reads inside them.

## What a run is given

- **Data.** The source and its language version, a `CatalogSnapshot`, the credential ids its imports name (`credentialIds`: import name to id, beside the snapshot, never in it), the trigger event, the instant it fired (`firedAt`, an ISO 8601 string; every clock read the program makes answers from it), the cost cap (`costCapMicrodollars`, absent for none) with what the run spent before this segment, and, on resume, the parked state. A run may also be handed addresses to suspend at (`suspendAt`: just before a statement, or before the k-th call a statement makes); the first flow to reach one parks there once.
- **The catalog snapshot** ([`catalog-snapshot.md`](catalog-snapshot.md)). The team's catalog as plain JSON: adapters and their schemas, credential names, plugins, models, and the saved files the program imports (file imports resolve from the snapshot's `files` only). Everything the engine knows of a plugin comes from the snapshot's `plugins`: the arguments a stage feeds it (`fedArgs`), the ones it must be handed (`requiredArgs`), what a plain call hands back (`output`), and whether it is `priced`.
- **A host.** The families below. A host may add fields to what lands before it is judged or run; the engine reads them as the module's own.

## Entry points

A run is entered one segment at a time. Each entry is one call into the engine with one JSON input, the host beside it; the engine opens one segment for it and closes it as it returns. Three engine calls serve every way in: `runMovement`, `resumeMovement` and `settleRaceFrame` (`movement_engine/run.ts`). What follows is each input, and which a run host passes in each situation. (Production's run host is `translation_graph/movement/execute.ts` and the resume drivers beside it.)

### The input every entry takes

```ts
interface RunInput {
  source: string;                         // the pinned version's source, byte for byte (a resume re-parses it, so every address is the same)
  languageVersion?: LanguageVersion;      // the pin the run started under; absent: the current version
  movementName?: string;                  // which movement in the file; absent: the file's only one
  event: TriggerEvent;                    // the event the run fired on (a resume passes the run's original); a run started from args reads none
  args?: BindingDescriptor[];             // a run a `fire` started: its function's arguments in order, each a saved descriptor (park-state.md); passed on every entry, as event is; absent: the run is started by event
  teamId: TeamId;                         // the team the segment is opened for
  runId?: string;                         // the run record; absent for a test or a dry run
  firedAt?: string;                       // ISO 8601: when the run first fired; every clock read answers from it
  seed?: number;                          // a whole number from 0 to 2^53 - 1: what the run draws at random from; absent: made from one id `ids.mint` gives as the segment opens
  costCapMicrodollars?: number;           // the cap, read by the run host as each segment starts; absent: no cap
  priorSpentMicrodollars?: number;        // what the run spent in its earlier segments; absent: 0
  capBaselineMicrodollars?: number;       // what the run had spent when last resumed from a limit pause; absent: 0
  limitPaused?: boolean;                  // the run is paused at a limit (see "Operator limit resume")
  catalog: CatalogSnapshot;
  credentialIds?: Record<string, string>; // import name to credential id
  dryRun?: boolean;                       // rehearse every target
  suspendAt?: string[];                   // addresses to suspend at, once each
  triggerMark?: number;                   // the arrival log's mark where the delivery that started the run was kept; for a run a `fire` started (`args`), the mark taken when the fire was made, from which its first entry opens the waits on its arguments; absent: the mark as the trigger's record enters
}
```

- A run host passes the run's own `firedAt` on every entry, the first included (production: the run row's `started_at`). Absent, the engine asks `clock.now` once as the segment opens and pins that, which a park does not survive.
- A run host makes a fresh `seed` for each run, keeps it with the run as it keeps `firedAt`, and passes it on every entry; it may pass one it was given instead, to repeat a run. A draw at random (`Number.random`, `List.shuffle`, `List.sample`) answers from the seed and the draw's place: the address of the statement it is in and its order among that statement's draws. So a run draws the same on every host, a run that waits draws as one that never waited, and members that finish in any order draw the same. A park keeps the seed (`randomSeed`, [park-state.md](park-state.md)), and a resume draws from it whatever seed it is handed. Absent, the engine asks `ids.mint` for one id as the segment opens and makes the seed from it, as it asks `clock.now` for a missing `firedAt`; each draw's trace entry shows the seed. A segment input with no seed fails a run that draws. The numbers are not for secrets, tokens or anything an attacker must not guess.
- The cap counts `priorSpentMicrodollars - capBaselineMicrodollars` plus what this segment spends.

### First firing

```ts
runMovement(input: RunInput)
```

- A fresh run: `priorSpentMicrodollars` and `capBaselineMicrodollars` are 0 (or absent), `limitPaused` is absent.

### Resume

```ts
resumeMovement(input: RunInput & {
  state: ParkedScopeState;        // the parked leaf's state, as park.sink stored it
  answer?: unknown;               // what to bind on a step-past resume (an ask's answer)
  reenter?: boolean;              // absent: false
  deferRaceSettlement?: boolean;  // batch mode; absent: false
  parkedOnEngine?: 'ts' | 'rust'; // the engine that parked it; absent: unknown
})
```

- **The engine.** `parkedOnEngine` is the engine the host recorded running the run's last segment (`trigger_run.engine`). The resume runs on it; a state the TypeScript engine parked fails its resume, saying so; absent, it is routed by the run's pin as a new run is. A race settlement carries it too. Each engine reads the park state version it writes ([`park-state.md`](park-state.md)).

- **The address.** `state.address` is the parked leaf's own address, the `address` its `commitTimerPark`, `commitAwaitPark` or `commitSuspension` was given. The resume descends the program to it through `state`'s frames and scopes.
- **Step past** (`reenter` false). The parked statement is done. The resume binds `answer` (when given) at `state.bindingName` and continues with the statement after it. An answer is a JSON scalar, or a curated row set `{ __correct: { type: string; rows: Array<{ fields: Record<string, unknown> }> } }`. A timer's `sleep` resumes this way, with no answer.
- **Re-enter** (`reenter` true). The parked statement runs again: an await re-checks its edge live and binds its own landing, an `until` timer re-tests its condition, and a limit suspension re-runs its statement, replaying the calls it had finished. `answer` is ignored.
- Which a host passes, by what the leaf was parked on:

| Parked on | `reenter` | `answer` |
|---|---|---|
| an ask (answered) | false | the validated answer |
| a timer `sleep` | false | absent |
| a timer `await until(…)` | true | absent |
| an await (woken) | true | absent |
| a limit suspension (operator resume) | true | absent |

- **What a resume checks.** With `nativeCheck` on (the in-process shim always sets it), the engine checks the parked text against the live catalog, and refuses a resume only for an error in code the run could still reach:
  - code the run has definitely passed is not held against it: statements before the parked position, in a body the run passes through, that is not a walk or collection closure body or a `race` arm, in a function no code that can still run names;
  - a plain value the run holds is checked as the type it had when it parked (`declared.type`), not the type the live catalog would give it now;
  - a record the run holds, and everything the later code can reach, is checked against the live catalog as before;
  - a state without `heldTypes`, or one where later code names a held value whose type could not be saved, gets the whole text check, and a refusal then adds the line `the whole text was checked, because the run holds \`<name>\` and its type could not be saved` for that value.
- **The forgiven log line.** A resume that forgave errors sends `log.write` one `info` line, `the resume's check forgave N error(s) in code the run has passed`, with `fields.forgiven`: each error's `code` and `line` (and `file` for a library, then `line` is the line inside that file). A refusal is still `MOVENG_CHECK`, naming each blocking error and its line.
- **A host with `nativeCheck` off** gets no check on a resume from the engine: the host checks the text itself, whole, before it resumes.
- The result says what became of the leaf: `parked` with `parkedAddress` (the same address: an await or `until` that re-armed; another: the branch parked further on), `cancelled`, or neither (the branch completed; see "Join closing").

### The check cache

A check refuses a wrong program and makes the answer a run needs: where each parameter's type is written, which waits a record opens, the import links, every name's written type. A host may keep that answer as a cache and hand it to later stretches of the same text, so they check nothing. The text is the truth: a cache that is lost or stale costs a check, never a different run.

The segment input of the Rust engine (with `nativeCheck` on) takes one more optional member:

```ts
checkCache?: {
  kept?: {                // an entry this engine handed back for an earlier stretch of this text
    key: string;
    zones: string[];
    systems?: { adapter: string; connection: string; schema: string }[];
    answer: object;
  };
}
```

- **Absent:** the stretch checks as it always has, and its `done` says nothing of the check.
- **Present:** the engine computes the key of this stretch itself, from its own input. The key covers:
  - the engine's build: the engine's, the parser's and the checker's versions, and a hash of the code that makes the answer, fixed when the engine is built (the build for speed and the build for size of one source share it, since their answers are the same data; an engine built from the published crates hashes only its own code, and the two versions name the rest);
  - the program's text and its pin (`languageVersion`);
  - the catalog as the check reads it: the stretch's catalog, with a resume's pinned libraries in place of the team's files and the snapshot's own `models` in place of the run's list;
  - of the connected systems' descriptions (each adapter's `schemas`), only those the check looked up, each as it is now or as absent. The entry lists them in `systems`. A system the text does not use can be described again, changed or not, and the key still matches. An entry without `systems` was made by a check that read every description (one that lists the fields of every system in a message), and its key covers them all;
  - each time zone the check asked about, and whether the host's zone database knows it now.
  - `upgradingFrom` is not in it: the engine's check never reads one.
- **The key matches `kept.key`:** the engine joins `kept.answer` and runs. It makes no check and no answer. A resume also skips its search of the code still ahead and its narrower check.
- **The key does not match, or nothing is kept:** the stretch checks exactly as with nothing handed in. A resume keeps its narrower check of the code still ahead, which forgives errors in code the run has passed: that is the case it exists for (the catalog or the engine changed while the run waited).
- **What `done` carries:** `check`, how the stretch came by its answer (`cached`, `whole`, `stillAhead`, or `host` with `nativeCheck` off). After a check of the whole text, `freshCheck` holds the entry to keep: hand it back as `kept` next time. A resume's narrower check depends on the parked state, so it hands back nothing. Both are set after the result's size is measured: they never make a result too large.
- **Which systems a run uses:** a host reads `systems[].connection` of the entry it keeps for a text to know which connected systems a run of that text needs described. It reads nothing else of an entry.
- **What a host hands in** is the entry of its own earlier stretch of this text. The engine recomputes the key; it cannot tell where the answer's content came from. An entry whose key matches but whose answer was altered is run as handed, as a host's answer to `check.program` would be: keeping it unaltered is the host's part.
- **Without a run:** the engine's `check_cache_entry` export takes `{source, languageVersion, catalog, snapshotModels?, kept?}` and answers `{freshCheck}` (the entry a stretch of that input would hand back) or `{refused: true}` (the check refuses the text). Handed `kept`, an entry the host keeps for the same text, it answers `{matches: true}` and checks nothing when the key computed from that input is the one `kept` was made under, as a stretch handed it decides. A host calls it at save, and before a run whose catalog changed, to learn whether the entry it keeps still holds.
- `check.program` and `nativeCheck` are unchanged.
- What each shipped host keeps: the embedded host keeps entries across runs, by its `checksKept` limit, and `recheck` replaces one in the background; the command line tool keeps them for one command only, handing each later stretch of a text the first stretch's entry (crates/lf/src/check_cache.rs), so a run woken in the command that started it checks once.

What the cache cannot know:

- The key covers the host's description of each connected system (the catalog it hands the stretch), not the system itself. A change in a system is seen only once the host describes it again. A check at every run never saw it sooner, since it read the same description.
- So the cache goes stale for a system only when the host's description of it changes: a connect, the host being told a schema changed, or the host describing it again. A change the description has not caught is met by the run at the statement that reads it, as before.
- When each shipped host describes a system again: the embedded host on a connect, on `schemaChanged`, at every save, and when a description is older than the limit for what asks; a run, and a delivery's judging, describe again only the systems the programs concerned use (packages/embed README); the command line tool at every command that checks or runs a program, since each command describes afresh every system it starts for that command (crates/lf/src/runs.rs, `describe_external`).

### Race settlement

- **Inline** (`deferRaceSettlement` false). A race arm that completes on resume persists its exports and decrements the race's frame, as a join branch does (see "Join closing"; a race's frame is pending one). The first to complete wins: in the same segment it cancels the arms still parked (`park.sink.cancelSubtrees`) and runs the race's continuation. A later one stops.
- **Batch mode** (`deferRaceSettlement` true). A host that resumes every resolvable leaf of a run in one pass (production's await drain) defers each race: a completing arm persists its exports and decrements the frame, but settles nothing, and the result lists the race's frame address in `deferredRaceFrames`. Once every leaf of the pass has been stepped, the host settles each listed frame once, so every branch that completed in the pass is a winner:

```ts
settleRaceFrame(input: RunInput & {
  state: ParkedScopeState;  // any completed branch's state from the pass
  frameAddress: string;     // one of the pass's deferredRaceFrames
})
```

- The settlement builds the race's answer from every completed branch's exports (`park.sink.collectBranchExports`), cancels the arms still parked, and runs the continuation after the race statement.
- Between the arm's segment and the settlement, the race is owed. A host keeps that durably, in the arm's own write, until the settlement's write: a host that crashes in between must still settle it. listen-fire keeps each as a `settle_race` work row (store-slot.md, `parks.commitSegment`), and never completes a run that owes one.

### Operator limit resume

- A run paused at its cost limit is resumed by an operator only. The host lifts the pause first, then resumes each leaf the pause suspended (`commitSuspension`) with `reenter: true`, `limitPaused` absent, `priorSpentMicrodollars` the run's spend, and `capBaselineMicrodollars` the run's spend at this moment, so the cap counts afresh.
- Any other entry into a run that is paused passes `limitPaused: true`. The woken branch takes its event (binds the answer, steps past the sleep) and then suspends before its next statement, joining the pause.

### Join closing

The decision that a join has closed is split between the engine and the run host.

- **The engine closes the frame.** A resumed branch that completes walks back up through its join frames (`parallel`, a fan-out, a race). At each one it persists its exports (`park.sink.persistBranchExport`) and decrements the frame (`park.sink.decrementJoin`). `closed: true` comes back for exactly one branch, which collects the exports (`collectBranchExports`) and runs what follows the join, in its own segment. Any other branch's segment ends there. Without `park.sink`, a resumed join closes only its own leaf.
- **The run host closes the run.** Whether the whole run is complete is not a host call: the host decides it from what its park sink persisted, once the segment has returned without parking, cancelling or failing. The run is complete when no join frame is still pending and no leaf other than the one just resumed is parked (production: `settleBranchComplete` in each resume driver). Complete, the host settles the run `success`; otherwise it records the segment's writes and keeps the run parked.

### What an entry answers

Every entry answers the segment's result (`MovementRunResult`, `movement_engine/run.ts`), or throws carrying the same result as far as it got.

- **`writes`** is every write, link, unlink and delete the segment made, in program order: as the program's text orders them, and the writes of concurrent branches (a collection op's members, a `race`'s or `parallel`'s arms) by branch index, each branch's writes together at the place of the fork. It is never the order the writes landed in, so two hosts that answer at different speeds get the same ledger. A write that cites another (`origin.writeIndex`; a provenance origin `{ kind: 'write', write }`) names its position in this list.
- **`trace`** is in the same order: each branch's entries together, in branch order.

### Waiting runs against a changed project (`waiting_fires`)

A call into the engine beside the three entries, which starts no run. A run that waits keeps the text it was started on; the `fire` it reaches later starts a run of a function as the project's current text declares it, and fails if that function is gone or no longer takes what the run holds. `waiting_fires` tells the host, ahead of time, which waiting runs may fail at a `fire`. It is an exported function of the artifact (`waiting_fires`, JSON in and JSON out, as `landing_misfits` is; `callWaitingFires` in `movement-lang/wasm/loader.ts`) and not an `EngineHost` method: the host passes everything it needs, and the engine asks the host nothing.

- **What the host supplies.** `{ catalog, runs }`: the project's current catalog (its `files` the current library texts), and one entry per waiting run and place it waits at, each:
  - `id`: the run's id, any JSON value, echoed back;
  - `source`: the run's saved root text;
  - `movementName`: the function it was asked to run (absent: the root's only function);
  - `libraries`: the library texts the run is pinned to, `{ path: text }`, resolved to text by the host (a parked state may hold only a hash of a library's text, `park.sources.load`);
  - `state`: one parked state, as the host stores it (a run parked at several places has one state per place, so the same `id` may appear more than once);
  - `own`: the current text of the run's own file, or `null` when the project no longer has it.
- **What comes back.** `{ findings, compared, unjudged, skipped }`.
  - Each finding is one `fire` the run can still reach whose arguments, typed as the run really holds them, may not fit the function now: `{ at: [line, col], file?, function, fails, target, parameter?, argument?, message, runs }`. `fails` is `MOVENG_FIRE_MISSING` or `MOVENG_FIRE_MISFIT`, the codes the fire itself fails with. `file` is the library the fire stands in, when it stands in one. `target` points at the function's declaration in the current text, and is empty when the function is gone. `runs` lists the ids the finding holds for, each once, in the order first seen; findings equal in everything but the run are one finding.
  - `compared` counts the fires judged, with or without a finding. `unjudged` counts what could not be compared, never guessed and never dropped: one for each fire whose types the comparison cannot establish either way, and one for each run it could not read. `skipped` is how many runs could not be read at all (a text that does not parse, a state that does not decode, a state a resume would refuse up front because of its version or because it is not a suspended run, a library the host did not supply); each adds 1 to `unjudged` as well (a run whose answer did not read adds one for each fire of its text instead).
  - A request or catalog that does not read answers `{ error: { message } }`. One unreadable run never fails the call.
- **What it is, and is not.** The comparison is of types, so a finding says the fire may fail: a run holding `"yes"` passes a parameter that stopped taking `"maybe"`. Only fires the run can still reach are compared: a statement the run has passed is not, and neither is a fire in an arm of the `if` the run waits in that it did not take (unless the `if` stands in something that can run again: a function that code still ahead calls, a loop body, a walk, a collection operation's closure, a `race` arm or a listen block); where the engine cannot follow the state, every `fire` of the text counts as reachable. The entry only reads: it writes nothing and refuses nothing, and a host that never calls it loses only the warning.

## The families

| Family | Methods | Optional for an embedder |
|---|---|---|
| `segment` | `open`, `close` | no |
| `adapters` | `resolve`, `call` | no |
| `llm.extractCall` | `call` | no (may throw, if the embedder's programs never call a model) |
| `llm.transforms` | `invoke`, `answer` | same as `llm.extractCall`; `answer` is optional: absent, a pure plugin is invoked as any other |
| `llm` | `arbitrateEntities` | same as `llm.extractCall` |
| `park.sink` | `recordJoin`, `commitTimerPark`, `commitAwaitPark`, `decrementJoin`, `persistBranchExport`, `collectBranchExports`, `cancelSubtrees`, `commitSuspension`, `commitLimitPause` | yes: absent, a run that reaches a park fails (a dry run) |
| `park` | `wake` | no (may throw, if `park.sink` is absent: only an await park asks for a wake) |
| `park.waits` | `mark`, `open`, `arrivals`, `note` | yes: absent, a run opens no waits, and an `await` on an adapter's edge fails as unsupported |
| `park.sources` | `save`, `load` | yes: absent, a park carries each library's text itself |
| `park.bindings` | `record`, `findBoundCounterpart`, `delete` | no (may throw, if no program binds) |
| `control.cancel` | `cancelled`, `cancelledNow` | no (answer `false` for a run nothing cancels) |
| `files` | `resolveFileText`, `render` | no |
| `locks` | `acquire`, `release` | no |
| `trace` | `append` | yes: absent, the trace is on the run's result only |
| `clock` | `now` | no |
| `ids` | `mint` | no |
| `runs` | `fire` | yes: absent, a run that reaches a `fire` fails (`MOVENG_FIRE_UNSERVED`) |

"No (may throw…)" means the family must be present, and a method of it may throw naming itself: the engine fails only a run that reaches it.

### `segment`

A segment is one entry into the interpreter: a fresh run, a resume or a race settlement (see "Entry points"). The engine opens one at each entry point and closes it however the segment ends (completes, parks, throws). The host's half of a segment holds the run and team it is for, what the segment's adapter calls have read (a read memo, so a record read three times is one request), how many third-party calls they have made (an adapter call ceiling supplied by the host), the pin they answer under, and the adapter instances and lock session it holds.

#### `segment.open`

```ts
request: { runId?: string; teamId: TeamId; languageVersion: LanguageVersion; hostFamiliesVersion: number }
answer:  { segmentId: string }
```

- `runId` is absent for a test or a dry run with no run record.
- `hostFamiliesVersion` is the version of this contract the engine speaks. A host refuses, by throwing, a version it does not serve or an open that names none, before it opens anything; the message names the contract, the version seen and the versions served (see [Versions](#versions)).
- One open is one segment: the answer is a fresh id, and every later call of the segment names it. The host answers each of those calls for this `runId` and `teamId`.
- **Persist:** nothing durable. The segment lives as long as the process serving it.
- **Retry:** not idempotent; each call opens a fresh segment. A failed open fails the entry before any statement runs.

#### `segment.close`

```ts
request: { segmentId: string }
answer:  { cost?: CostLine[] }
```

- `cost` is what the segment's adapter calls spent on priced work of their own (an adapter's model call to match a record). The engine charges it to the run as the segment ends, so it reaches the run's figures but not the cap check inside that segment.
- Closing forgets the segment's adapter instances and closes its lock session, releasing any lock still held.
- **Persist:** nothing.
- **Retry:** idempotent. Closing a segment that is not open answers no cost. The engine calls it exactly once per opened segment and logs (never raises) a failed close.

### `adapters`

The engine never holds a live adapter. It resolves an instance to data and an opaque id, then calls it by method name with one JSON argument.

#### `adapters.resolve`

```ts
request: {
  segmentId: string;
  adapterType?: unknown;                       // a JSON value the host keys its registry by; normally text (absent: a value naming none)
  credentialsId?: string;
  constructionArgs?: Record<string, string>;   // non-credential construction args, unquoted (Sheets' `spreadsheet:`)
  role: 'source' | 'target';
  dryRun?: boolean;                            // rehearse writes: capture, never make
}
answer: {
  instance: string;                            // opaque, meaningful only within `segmentId`
  adapterType: string;
  supportedTriggers: TriggerEvent['triggerType'][];
  capabilities: {
    traversal: { incoming: boolean; edgeProperties: boolean };
    resources: boolean;
  };
  methods: Array<AdapterMethod | 'iterateRelated'>;   // what the instance implements
  walksContainers?: boolean;
  webhookEventTypeId?: string;
  metaRecordType?: string;
}
```

- An instance is its resolution. Within a segment, resolving the same `adapterType`, `credentialsId`, `constructionArgs` (in any key order) and `dryRun` again answers the same `instance` id, whichever `role` asks. A rehearsal (`dryRun`) is a different instance from the live one. The host constructs the instance for the segment's team.
- `methods` lists the `adapters.call` methods the instance implements, plus `iterateRelated` when it streams a traversal (the engine walks the stream with `iterateRelatedPage`). An instance may stream, page, both or neither.
- **Rehearsal.** A `dryRun` instance captures each create, update, delete, link and unlink into the host's write sink instead of making it, and answers with ids it invents; its reads go to the live system. The rehearsal (the sink, the invented ids) belongs to the segment, because a write chained off a rehearsed parent routinely crosses systems.
- **Throws** when the adapter cannot be constructed (an unknown type, a credential it cannot load), and when the segment is not open.
- **The slug is a key.** An instance a program reads from a value names its slug with whatever the value holds, and the engine forwards it as it is. The host looks it up as a property key (its text: a list `["email"]` finds `email`); a slug that names no adapter is the unknown-type throw, a host error the engine treats as any other.
- **Persist:** nothing. **Retry:** idempotent within a segment.

#### `adapters.call`

```ts
type AdapterMethod =
  | 'listEntryPoints' | 'describe' | 'edgesFrom' | 'resolveEntity' | 'getFieldValue' | 'getRelated'
  | 'iterateRelatedPage' | 'preprocessInbound' | 'listEventTypes' | 'createRecord' | 'updateRecord'
  | 'deleteRecord' | 'linkRecords' | 'unlinkRecords' | 'ensureEventSubscription' | 'removeEventSubscription'
  | 'awaitKeys' | 'readRecord' | 'translateFilter' | 'getDedupRules'
  | 'describeOpaqueId' | 'invokeFieldFunction';

request: { segmentId: string; instance: string; method: AdapterMethod; args: object; budget?: Budget }
answer:
  | { result: unknown; cost?: CostLine[] }
  | { error: HostCallError & { kind: 'call_ceiling' | 'request_limit' | 'adapter_error' | 'budget' }; cost?: CostLine[] }
```

- **`budget`** is what the run may still spend when the call is made, as a priced call is given it, so a host that lends the module the models role can hold the module's asks to it. The engine sends it with every `adapters.call`; the Rust embedding API's `AdapterCall` (`listen-fire-engine`, `embed`) does not carry it yet. A host may ignore it. The figure is the cap less what the run has spent against it when the request is made, so a call in flight is not counted: two branches of one run that call at once are each handed the same figure, and together can pass the cap by what both spend before either answers. The engine does not clamp it, so it is below zero once the cap is passed; zero or less means the budget is spent. The Node host puts it before a module loaded in process too: `moduleHost` may lend `models` as a `ModelsFor`, whose models each step's call is given afresh, so an ask carries the figure less what the call's earlier asks cost and an ask at zero or less is refused in the budget's words without asking the product.
- **`cost`** is what the module answered the call spent on a paid service (its answer's `cost`, one `adapter:<label>` line per label), failed call or not. Both hosts answer it: listen-fire's from the module's answer, and the Node host from what the call charged while it ran (a module loaded in process charges `ctx.spend`, a module served as a process answers `cost`). The engine charges it to its ledger as the answer arrives, so the segment's next priced call already meets the cap the call took the run to. A host that does not carry it charges the run's spend itself, which the cap sees from the next segment.

- **`args` and `result`** are the adapter protocol's `params` and `result` for the method (`packages/engine-contracts/protocol.ts`, `METHODS`; prose in [`adapter-protocol.md`](adapter-protocol.md)). Three spellings are this boundary's own:
  - `describe` takes `{ typeId: string }`; a method with no input takes `{}`.
  - `iterateRelatedPage` takes the `getRelated` input plus `cursor?: unknown` (absent on the first page, then the last page's `nextCursor`), and answers `{ items: RelatedResult[]; nextCursor?: unknown }` (absent `nextCursor`: the last page). An instance that only streams is drained into one page.
  - `removeEventSubscription` answers `null`.
- **Not callable here:** `manifest` (`adapters.resolve` answers it as data), `iterateRelated` (an async iteration never crosses; the engine pages), and `resolveFileRef` (its answer is a byte stream; bytes stay on the host, which redeems a descriptor itself).
- **Why the result is wrapped.** A record-shaped result (a `readRecord`'s field values) can carry its own `error` field, so the answer is `{ result }` or `{ error }`, never a bare result.
- **An answer of nothing is `{}`.** A method that answers nothing (a `getFieldValue` of a field the record lacks) answers no `result`, which the engine reads as nothing; `{ result: null }` is null, a value. On the eval wire nothing would cross as null, so a node entry or a write built from the read would be present.
- **Errors as data:**
  - `request_limit`: the run has made as many requests to outside systems as one run may (`maxRunRequests` in listen-fire's `lf.yaml`). It carries the failure's `name`, `RunRequestLimitExceeded`. The engine fails the run with the message, and a collection op's `onError` never forgives it. Only listen-fire's host answers it ([run limits](run-limits.md#requests-to-outside-systems)).
  - `call_ceiling`: the segment has made as many third-party calls as one segment may. Only the TypeScript host answers it. The engine fails the run with the message, and a collection op's `onError` never forgives it.
  - `adapter_error`: the adapter failed, or the instance does not implement the method, or the segment is not open (the message names it). The engine fails the statement with the message, under the failure's own `name`, with `detail` on the error it raises. The host logs the original failure (class, stack, cause) at warn with the segment and run ids as it classifies it.
  - `budget`: a host may answer `{ error: { kind: 'budget', message }, cost? }` when a model ask of the module it called was refused past that budget. The engine reads it as a priced call's refusal: under a cap the run parks there, from the engine's own figures; with no cap the statement fails with the message. A host that ignores `budget` answers as before. What the call spent rides its answer (`cost`), failed or not.
- **Persist:** nothing; the host runs the call inside the segment's read memo and ceiling.
- **Retry:** reads (`describe`, `getFieldValue`, `getRelated`, `iterateRelatedPage`, `readRecord`, `resolveEntity`, `awaitKeys`, …) are idempotent. Writes are not: a host retries a write only where the adapter protocol says the method is idempotent.

### `llm.extractCall`

The extraction call's model call (`extract(content, Shape)`), which sends its prompt as blocks with cache breakpoints.

#### `llm.extractCall.call`

```ts
request: Priced<{
  segmentId: string;
  system: string;
  blocks: Array<{ text: string; cacheBreakpoint?: true }>;
  label: string;
  model: string;
  effort?: string;
  maxTokens?: number;
}>
answer: PricedAnswer<{
  parsedJson: unknown;
  rawText?: string;
  effortSteppedDown?: { from: string; to: string };
  continuations?: number;
  usage?: { inputTokens: number; outputTokens: number; cacheReadTokens: number; cacheCreationTokens: number };
}>
```

- The engine checks `control.cancel.cancelled` before each call; a cancel stops the run there.
- **A call that failed after its vendor billed it** (an answer cut short, for one) may be answered `{ error: { message, … }, cost }`, of any `kind` but `budget`, rather than thrown. The engine charges `cost` to its ledger as the answer arrives, so the segment's next priced call already meets the cap the call took the run to, and then fails the call with the host's error, as it fails a failed `adapters.call`. A host that throws instead charges nothing through the engine. Both hosts answer this way. The Node host answers so for a call it serves under its spend meter (`metered` in `@listen-fire/engine/public/models`) that charged the meter and then threw: the meter's lines are the answer's `cost`, and the thrown failure is its error, so the run fails with that failure itself. One that charged nothing is answered as a thrown failure, as before. The same holds for every priced answer (`llm.transforms.invoke`, `files.resolveFileText`). The cost may take the run past its cap: the call still fails with its own error, and the cap is met only at the segment's next priced call, if there is one.
- **The price checks before and after the call** are the host's. A host that fills the models role with a module that publishes prices (`models.prices`) refuses, as the budget's refusal and before the module is asked, a call whose prompt alone (its characters at four a token, at the model's input price) costs more than its `budget` leaves, and refuses an answer that spent tokens and reports no cost unless the module prices the model at nothing. `listen-fire` makes both. So does the Node host over a models role module (`modelsOverRole` in `@listen-fire/embed`, for an extraction and a judge's ask; `hostModelsOverRole` for a module's ask), by one client, in the same order and words.
- **Persist:** usage rows against the run (production bills each call to the run it names).
- **Retry:** the host's own. The engine asks once more for an extraction reply it cannot read, naming the issues, and retries nothing else. Transient provider errors are retried inside the host.

### `llm.transforms`

`through` stages and plugin calls. What the engine knows of a plugin comes from the snapshot; invoking it is the host's. A call's trailing options record is spread by the plugin's declaration into named inputs, and only the keys the plugin declares are sent.

- The bundled plugins are declared as data in the engine package (`movement-engine/public/plugins`: each one's signature and whether it is priced). A host builds the snapshot's `plugins` from those declarations and answers `invoke` for the ones it implements. The hosted product implements all of them, and fails as its plugins load if its implementations and the declarations differ. `listen-fire` does not build its snapshot from those declarations: it serves the plugins that modules provide, lists them in the snapshot, and answers an `invoke` by calling the module that provides the plugin.

#### `llm.transforms.invoke`

```ts
request: Priced<{
  segmentId: string;
  plugin: string;                              // as registered (dashes allowed)
  config: Record<string, unknown>;             // the author's named arguments, resolved
  extractedContext: Record<string, unknown>;   // the entity's extracted fields so far
}>
answer: PricedAnswer<{
  text?: string;
  data?: Record<string, unknown>;
  records?: Array<Record<string, unknown>>;    // each thing fetched; a stored document is a FileRef under `file`
  outcome?: string;                            // what became of the invocation, for the trace only
}>
```

- The engine refuses a plugin the snapshot marks `priced` before it starts once the run's cap is spent, without calling the host.
- **Persist:** whatever the plugin stores (fetched documents go to the document store and come back as descriptors).
- **Retry:** the plugin's own.

#### `llm.transforms.answer`

```ts
request: {
  segmentId: string;
  plugin: string;      // its catalog key (`@lf-platform/team/is_member`)
  args: unknown[];     // plain JSON, by position, as the listen judge asks; an options record, if given, is last, and the host spreads it by the plugin's declaration
}
answer: { value: unknown } | { unreachable: string }
```

- A pure plugin's answer (its spec says `pure: true`) called inside an expression: a wait's `WHERE`. The host answers it as it answers a listen's filter, from the answers it keeps by plugin and arguments (adapter protocol 2.10, [Pure plugins and their answers](adapter-protocol.md#pure-plugins-and-their-answers)), asking the plugin's module only for one it does not keep.
- **`unreachable`:** the host could not ask the module (it did not start, or the connection failed). The engine leaves the arrival it was judging unjudged and unnoted, and the arrivals after it with it; the run parks on its wait, and the host wakes it to judge them again once its module may answer (`listen-fire` a retry later, as a listen's waiting arrivals are).
- An error the module answers itself is no answer: the host fails the call, and the run fails, as any plugin call's error fails it.
- Optional: an engine asks only a host that serves it, and otherwise invokes the plugin (`llm.transforms.invoke`) for each arrival it judges.

### `llm`

#### `llm.arbitrateEntities`

The judge for identity matches the engine's own rules cannot settle (`unique by` with candidates the exactness rules leave ambiguous, or a lone fuzzy hit).

```ts
request: Priced<{
  segmentId: string;
  asserted: Record<string, unknown>;     // the write's identity fields
  candidates: Array<{ adapterType: string; externalId: string; recordType?: string; url?: string; data: Record<string, unknown> }>;
  recordType: string;
  constraints: unknown;                  // the held uniqueness constraints (translation_graph/uniqueness)
  languageVersion: LanguageVersion;
}>
answer: PricedAnswer<{
  index: number | null;                  // the candidate the write IS, or null to create
  judgeUnavailable?: string;             // the judge's failure message, when it could not be asked
}>
```

- `judgeUnavailable` is author-facing: the write notes "judge unavailable: <message>; created rather than merged". A host that could not ask answers `{ index: null, judgeUnavailable }`, never a throw.
- An `index` that names no candidate offered (past the end, negative, fractional, not a number) is a judge that could not say: the engine creates and notes it the same way, whatever the host answered beside it.
- **Persist:** usage rows. **Retry:** the host's own.

### `park.sink`

Where a parked flow's state goes, to be persisted and woken later. Every method here is the durable substrate's; an embedder without one leaves the whole family out, and a run that reaches a park fails ("needs the durable trigger-run substrate").

`address` is a flow's lexical address (`s0.b1.s0`); a frame's address is a prefix of its children's. `state` is a `ParkedScopeState`. Every request names its segment; the park belongs to the segment's run.

#### `park.sink.recordJoin`

```ts
request: { segmentId: string; frameAddress: string; parkedChildren: number }
answer:  void
```

- A join frame (a `parallel`, a fan-out, a race) is pending until its parked children resolve. A race records `1` however many arms parked (first wins).
- **Persist:** the frame's pending count.
- **Retry:** idempotent on (run, `frameAddress`): a re-run that reaches the same frame overwrites the count with the same value.

#### `park.sink.commitTimerPark`

```ts
request: { segmentId: string; address: string; state: ParkedScopeState; wakeAt: string }   // wakeAt: ISO 8601
answer:  void
```

- **Persist:** a timer park for (run, `address`) and the run marked parked. The host wakes it at `wakeAt` by resuming the run with `state` (not re-entering: the resume steps past the sleep).
- **Retry:** idempotent on (run, `address`).

#### `park.sink.commitAwaitPark`

```ts
request: { segmentId: string; address: string; state: ParkedScopeState; waitId: string }
answer:  void
```

- **An await on an adapter's edge** names the wait it parks on (`waitId`, from `park.waits.open`). **Persist:** an await park for (run, `address`), and the wait parked there, as one write. An arrival logged on the wait's record afterwards wakes the run, which re-enters the await and reads the wait's arrivals. A park and a log on one record's edge never interleave: either the log sees the park and wakes it, or the engine's read after the park sees the arrival.
- After this answers, the engine reads the wait's arrivals once more itself and calls `park.wake` when one landed while it parked.
- **A host may hold its parks to the segment's end**, with its `recordJoin`s, the finish of the leaf it resumed and where the run then stands, and write them as one, so a segment that dies leaves the leaf it resumed to be resumed again. Such a host withdraws a held park that `cancelSubtrees` names, reads each held wait's arrivals in that one write and queues the wake itself when any are unread, so a `park.wake` it was asked in the segment is already covered (listen-fire holds them; docs/contracts/store-slot.md, `parks.commitSegment`). The TypeScript run host (`@listen-fire/engine`'s `runParkHost`) does not: it writes each park as the engine makes it (the leaf and its wait in one write, `parks.commit`), so a segment that dies after parking one arm of a `parallel` leaves that arm parked, and the leaf it resumed is parked again by the next lease and resumed once more. Its drain ends each step with `parks.commitSegment` holding no parks: the resumed leaf finished with the races its arm won owed (`settle_race` rows) in one write, or the race the step settled discharged, so a race is owed by the store and never only by a drain that may die.
- **Retry:** idempotent on (run, `address`).

#### `park.sink.decrementJoin`

```ts
request: { segmentId: string; frameAddress: string; branchAddress: string; leafAddress: string }
answer:  { closed: boolean }
```

- Called as a resumed branch completes. `closed` is true for exactly one branch: the one that closes the frame and runs what follows the join.
- **Persist:** the decrement, claimed per `branchAddress` (each branch decrements at most once, even when re-scanned after a crash), and the closer's `leafAddress`.
- **Retry:** idempotent per `branchAddress`; a repeat answers the same `closed`.

#### `park.sink.persistBranchExport`

```ts
request: { segmentId: string; frameAddress: string; branchAddress: string; branchIndex: number; exports: unknown }
answer:  void
```

- A completed branch's values for the code after the join (a `parallel`'s slot), persisted before its decrement.
- **Persist:** `exports` for (run, `frameAddress`, `branchAddress`). **Retry:** idempotent (an upsert).

#### `park.sink.collectBranchExports`

```ts
request: { segmentId: string; frameAddress: string }
answer:  Array<{ branchAddress: string; branchIndex: number; exports: unknown }>   // ordered by branchIndex
```

- Read by the branch that closed the frame. **Persist:** nothing. **Retry:** idempotent.

#### `park.sink.cancelSubtrees`

```ts
request: { segmentId: string; subtreeAddresses: string[]; excludeLeaf?: string }
answer:  void
```

- The race cascade: once an arm wins, every park at or below each prefix (except `excludeLeaf`) is withdrawn: its park deleted (a wait parked there is parked no more, so a late arrival wakes nothing), and any join frame inside the subtree cleared.
- **Retry:** idempotent (a repeat finds nothing).

#### `park.sink.commitSuspension`

```ts
request: { segmentId: string; address: string; state: ParkedScopeState }
answer:  void
```

- An engine-initiated suspension: a flow that met the run's cost cap, or reached a `suspendAt` address. The resume re-enters at the statement and replays the calls it had finished. No wait, no wake time: resuming the run resumes it.
- Optional within the family: a sink without it cannot suspend, so a run that meets its cap there fails on the cap instead.
- **Persist:** the suspension for (run, `address`). **Retry:** idempotent on (run, `address`).

#### `park.sink.commitLimitPause`

```ts
request: { segmentId: string; limit: 'cost'; capMicrodollars: number; spentMicrodollars: number }
answer:  void
```

- The run has met a limit and is pausing. Called once, by the first flow to meet it, before any flow's `commitSuspension`.
- Optional within the family, like `commitSuspension`.
- **Persist:** the run marked paused, with the limit, what it spent and the cap. Production also emits the `Run Paused` system event.
- **Retry:** idempotent.

### `park`

#### `park.wake`

```ts
request: { segmentId: string; waitId: string }
answer:  void
```

- "Resume the run parked on this wait", the segment's run. After an await park is durable, the engine reads the wait's arrivals once more itself, its WHERE included. An arrival logged between the first read and the park woke nothing, because the wait was not parked yet. So when the second read finds one the WHERE takes, the engine asks for the wake. A record deleted meanwhile asks none: the wait keeps waiting. The resume re-enters the await, which judges and notes the arrival.
- When the second read cannot answer, the engine logs an error naming the wait and leaves the run parked without a wake; an arrival logged later wakes it.
- **Persist:** a queued wake that outlives the process (production: a `wake_await` work row).
- **Retry:** idempotent; a duplicate wake resumes nothing twice. A wake that cannot be queued throws; the engine logs it and the park stands.

### `park.waits`

A run's waits on listenable edges (docs/contracts/adapter-protocol.md, "Waiting on your system"). Every arrival a module reports is logged under a store-wide increasing seq; a wait is one row, this run waits on this edge of this record, reading the arrivals logged after its mark. The engine opens a wait where the record enters the run (the checker's `opensWaits` stamps): it takes the mark before the record enters (before a write), asks the record's adapter for the key (`adapters.call awaitKeys`), and opens the wait after. An arrival logged during the write therefore counts. A run a delivery starts has had its waits on its trigger, and on each record its trigger's arrival carries, opened by its host as the delivery was kept (the checker's `opensWaits` and `carriedAwaits` stamps on the fired function's parameter); the engine's open of the same run, edge and record when the record enters is that wait, from its first mark. An embedder without the family leaves it out: such a run opens no wait, and an `await` on an adapter's edge fails as unsupported. A rehearsal opens none, and its `await` binds an empty landing.

#### `park.waits.mark`

```ts
request: { segmentId: string }
answer:  { mark: number }   // an integer
```

- The latest seq logged: every arrival logged after this answers is above it.

#### `park.waits.open`

```ts
request: { segmentId: string; adapterType: string; edge: string; since: number; recordId?: string } & ({ key: string } | { gone: true })
answer:  { waitId: string }
```

- **Persist:** the segment's run waits on `edge` of the record the module keys `key`, reading the arrivals logged after `since`. `recordId` is the record's id, kept with the wait so a stranded wait names the record it lost ([system-events.md](system-events.md)); this engine always sends it.
- **`gone: true` instead of a key:** the module's `awaitKeys` answered the record gone. The wait opens all the same, without a key: nothing can arrive on it, so an `await` on it parks for good, and the host marks that park stranded ([stranded-waits.md](stranded-waits.md)). A run that already waits on this edge of a record already gone keeps that wait, as it keeps a wait on a record.
- **Retry:** a run that already waits on this edge of this record keeps that wait and its first mark: the same `waitId` answers.

#### `park.waits.arrivals`

```ts
request: { segmentId: string; waitId: string; wire: true }
answer:  { arrivals: Array<{ seq: number; identity: string; version?: string | null; landing: { recordId?: string; recordType?: string; fields: object } | null }> }   // on the eval wire
```

- The arrivals after the wait's mark it has not noted, in log order, the first of each identity and version only. A record reported gone is no arrival: its wait keeps waiting.
- An unknown wait throws.

#### `park.waits.note`

```ts
request: { segmentId: string; waitId: string; identity: string; version?: string; matched: boolean }
answer:  { counts: boolean }
```

- The wait judged an arrival, and whether its WHERE took it. It counts when it matched and the record did not match at its last noted arrival; an arrival noted before counts no more. The engine binds the first that counts.
- **Persist:** the note, for the life of the wait (the run's waits drop with its state).

### `park.sources`

The library texts a park pins ([park-state.md](park-state.md), version 2's `libraries`), each kept once by its content. A park names a library by the hash `save` answers; a resume reads the text back by that hash, whatever the team has saved since. The text is opaque to the host. Only the Rust engine asks (park state version 2). A host that parks must serve it: the engine's own `RunHostStore` and the Rust embedding's `Store` both require saving and loading library texts, with no refusing default, so a run that links a library and then parks never fails for want of it.

#### `park.sources.save`

```ts
request: { segmentId: string; source: string }
answer:  { hash: string }
```

- **Persist:** the text under its hash, once; saving the same text again is a no-op that answers the same hash. The core names a text `sha256:` + the hex digest of its UTF-8 bytes (`parkSources`, run_host/rules.ts), kept per tenant.
- **Retry:** idempotent. A text is never changed or deleted while a park may still name it.

#### `park.sources.load`

```ts
request: { segmentId: string; hash: string }
answer:  { source: string } | {}   // {}: no text under that hash
```

- **Persist:** nothing. **Retry:** idempotent.
- A resume whose state names a hash the store does not hold fails, naming the library.

### `park.bindings`

The symmetric correspondence store a `write … bind other { … }` keeps: "this record IS the counterpart of that one", in the segment's team. The engine skips every binding write on a dry run.

```ts
interface BindingEndpoint {
  adapterType: string;                          // any casing; the store normalises it
  credentialId?: string;                        // absent for construction-free instances and the KG
  constructionConfig?: Record<string, unknown>; // the instance's construction args, raw
  typeId: string;                               // the stable internal type id
  recordId: string;                             // the stable external record id
}
interface EncodedEndpoint { adapterType: string; instanceKey: string; typeId: string; recordId: string }
```

#### `park.bindings.record`

```ts
request: { segmentId: string; from: BindingEndpoint; to: BindingEndpoint }
answer:  void
```

- **Persist:** the binding, both directions. **Retry:** idempotent (re-asserting a binding is a no-op).

#### `park.bindings.findBoundCounterpart`

```ts
request: { segmentId: string; endpoint: BindingEndpoint; counterpart?: Omit<BindingEndpoint, 'recordId'> }
answer:  EncodedEndpoint | null
```

- The record bound to `endpoint`, restricted to `counterpart`'s instance and type when given; the most recently bound when there are several. **Retry:** idempotent.

#### `park.bindings.delete`

```ts
request: { segmentId: string; from: BindingEndpoint | EncodedEndpoint; to: BindingEndpoint | EncodedEndpoint }
answer:  void
```

- The self-heal: the bound record was deleted in its system, so the stale binding goes before a fresh record is created and bound. **Retry:** idempotent.

### `control.cancel`

The cooperative cancel gate. The engine asks it as a segment starts, before its first statement; before a statement that follows `cancelCheckEvery` statements (256 unless the segment input says otherwise) with no ask between; before a request it makes of its host (a read, a write, a link, a wait, a fire, a plugin or module call; not the trace, a log line or a lock's release), except the first request of a statement whose own ask, made just before it, answered no; and at the boundaries inside an extraction (every model call and plugin invocation). After a user's cancel, the run stops at the first ask that follows it, never mid-write: up to `cancelCheckEvery` more statements that make no request may run and leave their entries in the run's trace, and no read, write, link, wait or fire happens after that ask. A cancel a host stamps while one statement computes is first seen at that statement's second request or at the next statement's ask, so that statement's first request may still go out. A run cancelled while it waited stops before its first statement when it wakes. A host whose gate is the one of a run nothing can cancel (`NEVER_CANCELLED`, what a host that passes no gate gets) is never asked.

#### `control.cancel.cancelled`

```ts
request: { segmentId: string }
answer:  boolean
```

- Asked often, so a host debounces it (production: one read per three seconds, latched once true). Fail open: a read fault answers `false`.

#### `control.cancel.cancelledNow`

```ts
request: { segmentId: string }
answer:  boolean
```

- The same check without the debounce, for the run's final boundary, where a stale "no" would discard a cancel forever.
- The reason a run was cancelled is the host's to report; it never crosses.

### `files`

A file crosses as its descriptor (`FileRef`), never its bytes, and the descriptor stays on the host. The engine holds an opaque handle with the file's `name`, `contentType` and `size`: it hands a file to `files.resolveFileText` and gets text back, gets one back from `files.render`, and passes files through write fields, and the host is handed the descriptor for each. Every byte read is on the host, through a document the run's tenant owns or an adapter instance the tenant holds; any other is refused by name (`FileOutsideTeamError`). A parked run holds its files where the park format says one is (park-state), and the host makes each a file again on resume.

A descriptor is only ever data; the envelope that carries it is what makes it a file, and the engine marks the file it makes there (`fileValue`, `engine-contracts`). The envelopes: an adapter's `getFieldValue` answer at a field the catalog snapshot types `file` (or a list, dict, tuple or maybe-absent of them); a resource's `fileRef` slot; a field a plugin's declared output types `file`; `files.render`'s answer; a parked `file` (park-state). The same descriptor anywhere else — a webhook body's field, an answer at a `json` field, a knowledge-graph property — is data, whatever keys it carries, `__brand: "FileRef"` included. `__brand` stays the descriptor's spelling, read by nobody. The handle is opaque to the engine: the Rust engine holds a file as an opaque handle — on the eval wire `["F", id, { handle, name, contentType, size }]` from the shim, `["F", id]` back — while the shim keeps the descriptor in the segment's file table. The engine compares and carries `handle` (a FILE resource's `externalId`, a `file` provenance origin, the dedupe key) and never parses or reads inside it; a file's source — its credential, construction args, store, URL — never reaches it. The shim makes every file the envelope declares: an answer at a field whose declared type the engine names on the read (`filesAt`), each resource's `fileRef` slot in a `getRelated` answer over the reserved `_resources` reference the engine names so (`filesIn: "resources"`, `withResourceFile`; any other `filesIn` is refused), a plugin output's declared files, `files.render`'s answer, and a resumed park's files. The TypeScript engine, being retired, keeps the descriptor on its file value; the two behave alike. On both engines a file reads and prints as its opaque view — `name`, `contentType`, `size` and `handle` — and nothing else: a read of `source`, `url` or any other descriptor member is absent, and a file written into text (JSON, a prompt, a trace's sample, `TEXT.PAIRS`) is that view. The host is handed the plain descriptor for `files.resolveFileText`. A URL handle's owner fetches only a URL its configuration says it issued (email: its provider's storage — Mailgun's attachment URL, Resend's handle; WhatsApp: a URL this deployment exposed for the Meta door's media); any other is refused by name.

#### `files.resolveFileText`

```ts
request: Priced<{ segmentId: string; file: FileRef }>
answer:  PricedAnswer<
  | { text: string; rawTextId?: string }
  | { unreadable: 'unsupported_type' | 'bytes_unavailable' | 'extraction_failed' | 'no_text'; detail?: string }
>
```

- **Only the run's team's bytes.** Bytes are read only (a) from a stored document the team owns — on the store's own reading of the key (`keyOf`: exactly its bucket, no empty, `.` or `..` segment), a key under the team's prefix (`movement-files/<teamId>/`, where `FILE()` artifacts and a manual run's files are stored) or the team's `knowledge.document` row — or (b) through an adapter instance the run's segment holds for the descriptor's adapter type (matched by its credential and construction args where the descriptor names them), never one the descriptor would build. A manual file's handle is a stored document, read by (a). Anything else — another team's document, an adapter type the run holds no instance of, a URL no held instance owns — is refused by name: the host throws `FileOutsideTeamError` (`code: 'FILE_OUTSIDE_TEAM'`, `engine/files/file_outside_team.ts`), never an `unreadable` answer, so the run fails naming the file. A target's upload of a file, inside an adapter call, redeems it the same way.
- **A file a module owns whose bytes cannot be had fails the run, naming the file.** From 0.18.0 the answer is not `unreadable: 'bytes_unavailable'` for it: the host fails the call with `the file "{name}" could not be read: {why}` (a link that fails has its own text, see [module files](module-files.md)). `bytes_unavailable` is now the answer only for a file in the project's own store that the store cannot read back and for a file with no owner.
- Transcription and OCR are model calls, so the call is priced.
- The byte reads happen outside any segment: they are not counted against a segment's call ceiling and not kept in its read memo.
- **Persist:** the text (production: the team's `raw_text` table, whose id comes back as `rawTextId`; a test run stores nothing durable). **Retry:** idempotent.

#### `files.render`

```ts
request: { segmentId: string; content: string; type: 'pdf' | 'text' }
answer:  FileRef            // a document-store descriptor
```

- `FILE(content, type)`: the host renders the composed string (the older language; a `pdf` is the text on A4 in Helvetica, wrapped at the page edge, drawn without a browser by `@lf/pdf`'s writer; a character outside WinAnsi prints as `?`. Now a PDF is the `@lf/pdf` plugin's `pdf.render(text)`, and listen-fire refuses a `pdf` kind that only meets this family at run time), stores the artifact under the team's key prefix (what makes it the team's to read again), and answers its descriptor.
- **Persist:** the artifact's bytes in the document store. **Retry:** not idempotent (each call stores a new artifact).

### `locks`

Cross-run write locks. A token stands for one acquire.

#### `locks.acquire`

```ts
request: { segmentId: string; names: string[] }
answer:  { token: string }
```

- All or nothing: a failing acquire gives back what it took. A name another holder has is waited for, up to the host's timeout; then the acquire throws `write lock timeout: <name>`.
- The host opens the segment's lock session at its first acquire (scoped to the team `segment.open` named) and closes it with the segment.
- **Persist:** nothing durable (production: advisory locks on a connection per segment). **Retry:** not idempotent; each call answers a new token.

#### `locks.release`

```ts
request: { segmentId: string; token: string }
answer:  void
```

- Gives back exactly what that acquire took. A token released twice, or never acquired, throws.

### `trace`

#### `trace.append`

```ts
request: { segmentId: string; entries: MovementTraceEntry[] }
answer:  void
```

- The run's decision trace as it goes, so a caller can publish it before the run settles. The whole trace is on the run's result either way, and what was appended equals it.
- **When** (`RunInput.traceHandOver`, [run-trace.md](run-trace.md#the-hand-over)): held by default. The engine keeps each run-level statement's new entries (never a flow's from inside it) and appends them in one request just before its next other request (the ask whether the run was cancelled aside), before a collection function's members or a `parallel`'s arms start, once `maxHeldTraceEntries` (256) are kept, and as the segment ends. It awaits the answer before it sends the request that follows. With `traceHandOver: 'eachStatement'` it appends each run-level statement's new entries once the statement is done, and the rest as the segment ends. An engine that dies without ending its segment loses what it held: up to `maxHeldTraceEntries` entries, where after each statement it lost at most one statement's.
- **Recording** (`RunInput.recording`, [run-trace.md](run-trace.md)): what the entries carry beyond today's. Absent, they are exactly today's. A statement whose new entries are all of the kinds a recording adds asks no `trace.append`: they go with the next hand-over of today's kinds, or as the segment ends, so a host gets as many requests as it did before it asked to record.
- **Persist:** the caller's choice (production: the live run view; a host that shows each statement as it ends asks for `eachStatement`). **Retry:** not idempotent; entries are appended in order, exactly once each.

### `clock`

The engine reads no clock of its own. Every instant it needs that is not the run's firing instant comes from here: a sleep's wake time and an `every` timer's, the pin of a segment handed no `firedAt`, the instant a `WITHIN` measures recency from (one `clock.now` request per row the `WITHIN` is evaluated on: a hop filter holding one, over N rows, asks N times), and every measured duration on the trace (a plugin invocation's, a model call's).

#### `clock.now`

```ts
request: { segmentId: string }
answer:  { nowIso: string }   // ISO 8601
```

- The engine adds a sleep's duration to the answer for `commitTimerPark`'s `wakeAt`.
- A measured duration is the difference of two answers, so each costs two `clock.now` requests: one before the plugin invocation or model call it measures, one after.
- A host may answer one instant for the whole segment (the test host answers the instant the segment opened at), or the wall clock (production). The engine refuses an answer that names no instant.
- **Persist:** nothing. **Retry:** idempotent.

### `ids`

The engine mints no id of its own. An extraction stamps each source and fetched file it carries as a resource with an id from here.

#### `ids.mint`

```ts
request: { segmentId: string; count: number }   // count ≥ 1
answer:  string[]                                // exactly count distinct, non-empty ids
```

- An id is unique within the segment's team; production answers UUIDs (a stored resource's id is a UUID), the test host `id-1`, `id-2`, … in the order asked.
- The engine asks once per batch, never with `count` 0, and refuses an answer that is not `count` distinct strings.
- **Persist:** nothing. **Retry:** not idempotent: each call mints fresh ids.

### `runs`

The runs a `fire Name(arguments)` asks for. The firing run does not wait for the run it starts, and binds nothing from it.

#### `runs.fire`

```ts
request: { segmentId: string; file: string | null; function: string; imported: boolean; args: unknown[]; key: string }
answer:  { run: string } | { refused: 'cap' | 'missing' | 'misfit'; message: string }
```

- **The function:** a top level function of the project, which the host starts on the current text of the file that declares it. `file` names that file as an import names it; `null` is the run's own root file. `function` is the name the file declares, never an alias the firing file imported it as.
- **`imported`:** true when the fire reached the function through an import of the file the fire is written in; then the host starts it only if that file still exports it. False for a function of the fire's own file, including a library's fire of its unexported neighbour, which names that library as `file`. `file` alone cannot tell these apart.
- **`args`:** one saved descriptor per parameter, in the order the function declares them, on the eval wire as a park state is ([park-state.md](park-state.md)). The host keeps them as it keeps a park state, a file as its descriptor rather than the firing segment's handle, and hands them to the new run's input as `args` on every entry of that run, each file made in that entry's own file table as a resumed park's files are. Data and records come back as they were sent. Each stands alone: a record names its system and carries none of the firing run's waits.
- **`key`:** the fire's address (`s1.i0.s2`): two fires in one run share it only when one statement fires twice in one place.
- **The answer:** the run started, by its id. Or a refusal with a message for the author, which fails the firing run: `cap` (`MOVENG_FIRE_CAP`) when the host will start no more fired runs (the limit is the host's to scope: `listen-fire`'s is `fireLimit`, per project, and counts the fired runs still open); `missing` (`MOVENG_FIRE_MISSING`) when the function is gone or no longer exported to the file that fired it; `misfit` (`MOVENG_FIRE_MISFIT`) when the arguments no longer fit it as its file reads now. Any other answer fails the run as malformed.
- A dry run asks nothing: it traces the fire with no run.
- **Files in `args`:** a host that serves `fire` stores the file arguments before the fired run can start, because that run may start much later, after a vendor's link has expired or its module is no longer connected. A file the host already holds is passed as it is. A file that still lives at a vendor is fetched through its module's `resolveFileRef`, stored in the firing run, and the fired run is handed the stored file. If any file cannot be stored (its module is not connected in the firing segment, the fetch fails, a limit is met) the `fire` fails by name and starts no run; files stored before the failure are left to the collector. `listen-fire` makes this check after it has found that no run exists for the fire, so a repeated `fire` fetches and stores nothing, and it holds each `fire` to 200 stored files and 1,073,741,824 bytes.
- **Persist:** the new run. **Retry:** idempotent per fire. A host MUST start one run for each (the firing run, its attempt, `key`), however often the request is repeated, and answer that run's id each time: the engine's stretch may be tried again after a crash, and the fire in it asks again. A rerun of the firing run is a new attempt, so the same `key` starts a new run, and the runs an earlier attempt started stand. `listen-fire` derives the new run's id from the firing run, its attempt and `key`, and keeps a receipt under the same three.

## Spend

The engine keeps the run's ledger (`movement_engine/run_context.ts`). The budget it sends with each priced call is the run's cap less what it has spent against it (`null` with no cap), and every answer's `cost` is charged. An `adapters.call` carries the same budget, for a module that asks the host for a model. A host refuses priced work past the budget by answering a `BudgetRefusal` carrying what the call spent first; the engine charges that, raises the run's cap (`RunCostCapExceeded`) from its own figures, and suspends the run there (`park.sink.commitLimitPause`, then `commitSuspension`). A priced call that fails after it was billed is answered as a `FailedPricedCall`: the engine charges its cost and fails the call with the error. One cost reaches the run's total without passing the engine's ledger: a model call a judge or a module asked that ends after the request it was asked under was answered. No answer is left to carry it, so `listen-fire` adds it to the run's total when the segment ends, and the cap counts it from the next segment; one that ends after the segment ended is charged to no run, and a warning names it. A priced call still in flight when another call fails, or when another arm wins a race, is not such a cost: the engine ends a combinator only once each of its arms in flight has stopped, so that call's answer reaches its ledger before the segment ends.

## The Rust engine's requests

The Rust engine (`crates/movement-engine`; the engine for the language of this release, by the run's pin alone) is an engine, not a host: it runs a segment the run host opened (`inRunContext` in `movement_engine/run.ts`), and its shim (`movement_engine/rust_host.ts`) forwards each request it makes to the run's `EngineHost`. Every request that names an `EngineHost` method is that method's request, in the shape above, with the segment's id; the engine's slice reaches `segment` only through the run host, and `adapters.resolve`, `adapters.call`, `llm.extractCall.call` (an extraction call, `extract(…)`, `extractOne(…)`), `llm.transforms.invoke`, `llm.arbitrateEntities`, `files.resolveFileText`, `files.render`, `park.sink.*` (a timer, a suspension, an await's park on its wait, a limit pause, and a combinator's join: `recordJoin`, `persistBranchExport`, `decrementJoin`, `collectBranchExports`, `cancelSubtrees`), `park.wake` (an arrival that landed while an await parked), `park.waits.*` (a run's waits, opened where their records enter and read at the `await`), `park.sources.save` and `park.sources.load` (a park's library texts), `control.cancel.*`, `locks.*`, `trace.append`, `clock.now` and `ids.mint` itself. It asks `ids.mint` for an extraction's resources (once per batch, in the tree's order). A wait asks the record's adapter for its key (`awaitKeys`) through `adapters.call`, once per adapter and edge as records enter; a plain `await` on an edge that can also be listed lists it first (`getRelated`). `parallel` and `race` arms run as concurrent flows: their requests are in flight together, interleaved as the TypeScript engine's arms interleave them, and effects take the run's in-run locks in the same order.

- **What it refuses.** A program reaches the engine only past the checker, the one gate; a program pinned to a release of another compatibility key is refused before anything is asked (`MOVENG_LANGUAGE_VERSION`, naming the pin and the remedy), and a construct the engine has not ported, or a parked state it cannot read, fails the run with `MOVENG_UNSUPPORTED` and a stable reason (`crates/movement-engine/README.md`, "Refusals"). No engine runs it instead.
- **The values on the eval wire.** `adapters.call`'s `args` and `result`, a park's `state`, a plugin's `config` and `extractedContext`, a file's descriptor, and the answers of `llm.extractCall.call`, `llm.transforms.invoke` and `files.resolveFileText` cross between the engine and its shim on the eval wire (`wire: true`; `crates/movement-engine/src/env.rs`) and reach the host as plain objects. The eval wire carries plain JSON: a list is `["l", items]` and an object `["o", [[key, value]…]]` in its own key order; `undefined`, `NaN`, `±Infinity` and `-0` cross as `null` and a lone surrogate as U+FFFD; nothing crosses by identity (an object reached twice is written twice, a cycle or a function is refused). A value is data or one of the engine's records, and the two never share a form: every object the host sends is data, whatever keys it carries (a `kind` naming an engine binding's included); a record whose binding object is data (the event) reaches the host as `["x", id, descriptor]`, the host hands it back as `["x", id]`, and no other record crosses. A model reply's `parsedJson` reaches the engine in `JSON.parse`'s key order. A remote host serves the JSON shapes above.
- **Positions by handle.** Between the engine and its shim, an `adapters.call` whose argument object leads with a `position` (`getFieldValue`, `getRelated`, `iterateRelatedPage`) names it by `positionRef`, a number per position object of the segment, and carries the position itself (`position`) only the first time. The shim keeps the segment's positions and hands the host `{ position, ...args }`, the very object it registered, so the host sees the method's request in the shape above. A remote host of the Rust engine keeps the same table (`crates/movement-engine/README.md`, "Positions by handle"). The table lives exactly as long as the segment: it starts empty when the segment opens, is dropped when it closes, and is never written into a park; a resumed run's segment numbers its positions from 0 again.
- **A traversal an expression reads.** A walk a fold, an `EXISTS` or a field read off hops makes (`COUNT(crm-[c:companies]->)`) asks one `adapters.call` `getRelated` per origin record and hop, even of an instance that streams, as the TypeScript engine's expression walk does; a pick (`x = FIRST(…)`) walks as a block head does, `iterateRelatedPage` by page for an instance that streams. An `EXISTS` asks every hop of every subject before it reads its WHERE. A walk down what an extraction yielded, and an `IS` test, ask nothing.
- **An extraction's requests.** Per extraction call: `clock.now`, the cancel gate, `llm.extractCall.call` (asked again once where the reply is unreadable), `clock.now`; per through-free region of the tree: a plugin of a `through` stage is one `llm.transforms.invoke` with `clock.now` either side; a source file is one `files.resolveFileText`; the resources without ids are given them in one `ids.mint` (the `from` text, source files and the bundle's files), and every record's fetched files in a second, in the tree's order. Branches the TypeScript engine runs side by side are in flight together, at most four at a time. The engine never validates a reply on the host: an unreadable one is asked again once with the issues named. A plain plugin call outside an extraction is one `llm.transforms.invoke` between two `clock.now`. On a host that can cancel, the cancel gate is also asked before each of these requests (`control.cancel`).
- **Inputs only the Rust engine takes.** The shim reads each from its own process or deployment, so the engine reads no environment:
  - `extractionFileChars`: how much of one source file's text an extraction prompt takes (extraction.ts `maxFileChars`, 50,000 when absent), the deployment's `EXTRACTION_FILE_CHARS` as written, a fraction included.
  - `maxCallDepth`: how many named calls deep one run may nest from version 3 (call_depth.ts `maxCallDepth`), the deployment's `MOVEMENT_MAX_CALL_DEPTH`.
  - `extractionTiers`: what the deployment buys for each extraction tier (`extract "careful" from …`), the deployment's `EXTRACTION_TIERS` parsed (ai_tiers.ts `extractionTierAssignments`): an object from a tier (`quick`, `careful`, `thorough`) to `{ model?, effort? }`, each member over the built-in row's (sonnet at `low`, `high`, `xhigh`). Optional; absent, or a tier it does not name, is the built-in table; the language version stays as it is (a tier's settings are the platform's, not the program's).
  - `limits`: what one segment may consume (run-limits.md: `{maxSteps?, maxTextBytes?, maxCollectionItems?, maxResultBytes?}`), the deployment's `MOVEMENT_MAX_STEPS`, `MOVEMENT_MAX_TEXT_BYTES`, `MOVEMENT_MAX_COLLECTION_ITEMS` and `MOVEMENT_MAX_RESULT_BYTES`; each absent one is the engine's default.
  - `maxReturnedDepth`: how deep a value the movement returned may nest for the host to take it as `returned` (returned_depth.ts `maxReturnedDepth`, 128 when the shim asks, at most 500), the deployment's `MOVEMENT_MAX_RETURNED_DEPTH`. Absent, the engine's own limit of 3000 levels. Past it the run completes and `returnedUnwritable` says `a value nested more than N levels deep can not be handed to the host`. The shim sends it, with `recordsReturned: true`, only for a run whose caller passed `readsReturned: true`; a run that does not ask sends neither. A value that would take the result past `limits.maxResultBytes` completes the run too, its `returnedUnwritable` saying `a value that makes the result larger than its limit of N bytes can not be handed to the host`.
  - `cancellable`: whether anything can cancel the run. The shim sends `false` for a host whose gate is `NEVER_CANCELLED`, and the engine then asks no `control.cancel` at all, as if every answer were no. Absent, true: the gate is asked as `control.cancel` says.
  - `cancelCheckEvery`: the most statements that run between two asks of `control.cancel`, a whole number from 1. Absent, 256. The shim passes `RunMovementInput.cancelCheckEvery` through; the embedded host passes its `limits.cancelCheckEvery`, and the tool leaves it absent.

  The engine also reads the catalog snapshot's `plugins` as the run starts, to decide what a plugin's plain call binds (its declared output under the movement's pin) without a host call.
  It holds an extraction call's written `model` to the snapshot's `models`, the list the checker held it to (catalog-snapshot.md), as the TypeScript engine does: a model outside it fails the run with `MOVENG_RUNTIME`, the list printed. The in-process shim always sends that member, filled from the deployment's reachable models where the snapshot has none; a snapshot an embedder sends without it leaves such a call unreproduced.
- **The trace, held until the engine next asks.** Held, one `trace.append` carries every entry the statements since the last one traced, at any depth, just before the engine's next other request, and once more as the segment ends for what was held and what a park or a failure left. With `traceHandOver: 'eachStatement'`, one carries every entry one statement traced, as the TypeScript engine publishes. Either way the run's trace is the same entries in the same order as the TypeScript engine's. Two optional inputs choose it ([run-trace.md](run-trace.md#the-hand-over)), neither read from the environment:
  - `traceHandOver`: when the trace reaches the host, `held` or `eachStatement`. Absent, `held`. Another value is declined, `trace_hand_over_unknown`. The shim passes `RunMovementInput.traceHandOver` through; the embedded host and the tool leave it absent.
  - `maxHeldTraceEntries`: held, the most entries kept before they are handed over anyway, a whole number from 1. Absent, 256; 0 is declined, `max_held_trace_entries_zero`. The shim passes `RunMovementInput.maxHeldTraceEntries` through.
- **The budget is the engine's.** The engine keeps the run's account for its segment, sends the budget with each priced call (the judge's, `llm.arbitrateEntities`, among them) and charges the cost each answers; the segment's charges reach the run's account as the segment ends. The engine refuses a priced plugin and a model call (`llm.extractCall.call`, `llm.arbitrateEntities`) itself, before the host is asked, once the run's own figures meet the cap, so the cap holds on a host that ignores the budget; the host refuses past the budget too (a file's text, and a call that would overshoot mid-call): a budget refusal that takes the run's own figures to its cap suspends the run at the next refused paid call, just before its statement, as the TypeScript engine does (`commitLimitPause`, then `commitSuspension`), and a run entered with `limitPaused` or `suspendAt` suspends where the TypeScript engine would.
- **What the host serves.** The shim hands the engine the methods the host serves (`servedHostMethods`, the list a recording names), and the engine asks an optional `park.sink` method only of a host that serves it: a host that cannot suspend (no `commitSuspension`, where the TypeScript engine's `canSuspend` is false) or park a timer is asked nothing, so the run makes the TypeScript engine's requests and no other.
- **The clock is the host's.** Every clock read a program makes (`DATE.TODAY`, a write's mutation context) answers from the run's pinned instant (`now` in the segment's input): `firedAt`, or, handed none, the run host's `clock.now` as the segment opened. Every other instant is a `clock.now` the engine asks where the TypeScript engine asks it: a sleep's wake (the answer plus the sleep) and the instant a `WITHIN` measures from (once per comparison in an expression, once per conjunct of a filter that reaches one, once per record of a `unique by` narrowing that reaches one). The engine reads no clock of its own.

Four requests are the Rust engine's own: they are not `EngineHost` methods, and no embedder serves them. The shim answers them in process, and a test holds every request it routes to the manifest above or to this list (`ENGINE_OWN_ROUTES`):

| request | answer | why it is not on the host |
|---|---|---|
| `check.program { source }` | `{ diagnostics, link?, stamps }`, checked in the host's release's language (the run's pin was held to the rule at its entry), the checker's AST stamps by path (a call nested in an expression, which the checker reads once per place, continues the path through its slot: `<slot>/nested/<start>-<end>/value`, its extent in the slot's text; program_check.ts); a program that fails its check gets no answer, and the run fails with `MOVENG_CHECK` (or `MOVENG_PARSE`, `MOVENG_LANGUAGE_VERSION`) as the TypeScript engine's does. It names no segment: the in-process run host checks before it opens the segment, as the TypeScript route does, and answers the request from that check, so a program that fails it makes no host request on either engine | the checker is TypeScript until it is ported |
| `check.compatible { source, file?, declaration, schema, recordType, path? }` | `{ fits }`, whether the instance schema's `recordType` carries everything the file's node declaration `declaration` declares (its `extends` folded in), by the checker's comparator (`surfaceMisfit`); `{ undescribed: true }` when the schema enumerates nothing at that type. `file` names the snapshot's file that declares it (a library's), in place of `source`; `path`, the declared nodes walked from the declaration's root, compares the record with the node there, as a landing across an edge is compared (the record a synthesised node's edge holds) | an `IS <Decl>` test of a record a system describes (the event, a handle, a landed record): the verdict is the checker's assignability over its field types, which stays TypeScript with the checker |
| `log.write { lines }` | `undefined`; each line `{ level: 'info' \| 'warn', message, fields }` written to the platform's log, the run's id added; sent as the statement that wrote them ends, after a held trace and before that statement's own entries are handed over or held | the log lines the TypeScript engine writes (an extraction stage skipped, a plugin's empty argument, a continued answer, a source file truncated for the prompt, a refinement kept) |

## Changes

- **Within version 3 (unreleased): the trace is held until the engine next asks.** `trace.append` keeps its shape and its entries; a host gets fewer, larger requests, each awaited before the request it precedes. A host written for one request per statement reads them unchanged, so the version stays. The run's input takes `traceHandOver` (`'eachStatement'` restores one request per statement) and `maxHeldTraceEntries` (256), both optional.
- **Within version 3: `adapters.call` carries `budget`, and may be answered a `budget` refusal.** An optional member a host may ignore, so the version stays.
- **Version 3, still: a refusal on an adapter failure.** `HostErrorDetail` gains an optional `code` and `refusal`; absent, the failure reads as before. Every host does the same three things, and the host never decides whether a refusal reaches a handler (the engine does):
  - **It copies** the module's `code`, and from a refusal its `kind`, the module's own sentence (`message`) and its `fields`. Which hosts copy the `code` of which failure:
    - the `lf` host and the TypeScript host over the wire copy it from every failed module answer;
    - the TypeScript host in process copies it from a write error (the kit's classes, or a subclass of them), and keeps the `code` member of any other error as it did;
    - the embedding entry copies it only for a refusal (`AdapterReply::refused`); a plain `AdapterReply::error` has no `code`.
  - **It hands on one shape**: `{ "kind": "LegalHold", "message": "Held for case C-7", "fields": { "caseId": "C-7" } }`, with `fields` always an object (`{}` when the module sent none).
  - **It drops** a refusal that is not an object or whose `kind` is not non empty text, so the failure is a plain write not applied; and `fields` that is not an object becomes `{}`.

  The host's own `message` names the kind after the code (`write_not_applied (LegalHold) — <module sentence>`).

  **The engine decides.** It reads a refusal only on the failure of the call that creates or updates the written record (`createRecord`, `updateRecord`), and only when `code` is `write_not_applied` and the refusal has a kind. A refusal on any other call (the find before a write, a read) and a `write_may_have_applied` failure stay what they were.
  - **A write with a handler** whose refusal's kind the record type declares (the catalog's `refusals`) runs the handler, with `why` holding `Kind`, `Message` (the module's sentence) and each field a declared kind carries.
  - **A write with a handler** refused with a kind the type does not declare fails the run, `MOVENG_WRITE_REFUSAL_UNDECLARED`: ``module `crm` refused a write of `Deal` as `Frozen`, which `Deal` does not declare``. The engine checks the kind, never the fields.
    - **`refusedBy`:** that failure's error carries an optional `refusedBy`, the `ref` the host gave the refused call, so a host can find that call's refusal. A host uses it only to say the write was not applied (`writeFailed`, `writeRefused`); a host that ignores it loses only those two members, and the run fails the same way.
  - **A write with no handler** fails the run exactly as before: the same error, code and trace.
- **Within version 3, the optional `runs` family (`fire`).** Additive: an optional family, so the version stays. A host without it fails a run that reaches a `fire`, naming the family. Its request carries `imported`, so a host can hold an imported function to its file's exports and leave a library's own neighbour reachable.

- **Version 3, unchanged:** `trace.append` carries a recording option's places, addresses and kinds when the run's input asks for them (`RunInput.recording`, [run-trace.md](run-trace.md)); with none, its entries and requests are today's.
- **Version 3 (0.16, who acted is a claim).** A method removed, so the version moves:
  - **`lookup`** is gone, with `lookup.resolveActingUser`: 0.16 retires `@user_*` and `@actor_*`. Who acted is a claim on what lands (a field whose type carries a brand), and who that is to a host is a host function's answer, a pure plugin the host serves ([Pure plugins and their answers](adapter-protocol.md#pure-plugins-and-their-answers)).
  - **`adapters.call`** no longer calls `getActorCandidates` or `extractActor` (adapter protocol 2.10).
  - A version 2 host is refused at `segment.open` (`segment.open carries host families version 2, which this host does not serve (supported: 3)`). A host that also runs 0.15's engine serves version 2 to it, with `lookup`.

- **Version 2 (0.13, waits on listenable edges).** A change in meaning, so the version moves:
  - **`park.waits`:** new, optional: `mark`, `open`, `arrivals` and `note`. An await on an adapter's edge reads the wait its record opened when it entered the run, not the adapter's `resolveAwait`. `open` takes `gone: true` in place of a key for a record already gone, and the record's `recordId`; `arrivals` answers no `gone` (a deleted record leaves its wait waiting, [stranded-waits.md](stranded-waits.md)).
  - **`park.sink.commitAwaitPark`** takes `waitId` in place of `adapterType` and `correlationKey` for an await on an adapter's edge, and **`park.wake`** takes `waitId`; neither takes a key any more.
  - **`adapters.call`** may call `awaitKeys` (adapter protocol 2.5); the engine no longer calls `resolveAwait` or `wakeKeys`.
  - **`park.callbacks`** is gone, with `fireCallbackBody` and the run input's `fire`: `callback(…)` retired at 0.13 (a form from `@lf/forms`, a module removed in 0.18, or buttons on a message, replaces it). The engine refuses a `callback(…)` that reaches it as one the checker should have caught.
  - The run's input takes **`triggerMark`** (the Rust engine's): the arrival log's mark where the delivery that started the run was kept.
  - A version 1 host is refused at `segment.open` (`segment.open carries host families version 1, which this host does not serve (supported: 2)`).

- **Within version 1, the optional `park.sources` family (shrink-park, 2026-10-16).** Additive: an optional family, which a host without it leaves out, and the engine then writes each library's text into the park itself.

- **Within version 1, `check.compatible` takes `file?` and `path?` (PLAN-08B Task 2).** Additive (an engine's own request, as chunk 7A's): a declaration a library writes is named by its file, and a record a synthesised node's edge holds is compared with the declaration's node at `path`.
- **Within version 1, a lone surrogate crosses (chunk 8A).** Additive, so the version holds: a text holding a lone surrogate, which the round trip and the Rust engine's shim refused, now crosses — over JSON text as the `\udXXX` escape `JSON.stringify` writes, on the eval wire as `["s16", units]` ("The values on the eval wire"). A host that stores what it is handed (a parked state) stores the escape as written; a store that refuses it (Postgres `jsonb`, which the parked-run tables use) refused it from the TypeScript engine before and refuses it from either engine now. A remote host's own JSON reader may not read the escape as `JSON.parse` does: a strict one replaces it with U+FFFD (Go's `encoding/json`) or refuses the text (Rust's serde_json), so a host in another language reads and writes it with an escape-aware reader, as this engine does (`crates/movement-engine/src/js_string.rs`).
- **Within version 1, the Rust engine's requests and inputs (chunk 7A).** None is an `EngineHost` method or a required member, so the version holds; an embedder of the Rust engine serves or sends each as "The Rust engine's requests" says:
  - **`localZone`** (input, optional; retired in the 0.12 line, where a date-time text with no offset is UTC: the engine no longer reads it and the shim no longer sends it): the zone an offset-less date-time text was read in; absent, UTC.
  - **`extractionTiers`** (input, optional): the deployment's tier table; absent, the built-in rows.
  - **`check.compatible`** (engine's own request): the checker's assignability, for `IS <Decl>` of a system's record.
  - **The files family's opaque handle:** the engine holds a file as an opaque handle with its `name`, `contentType`, `size` and `handle`, and the host is handed the plain descriptor (`files.resolveFileText`, write fields); a file is made only where an envelope declares one.
  - **`check.program` before the segment:** the in-process run host checks a program before it opens the segment and answers the engine's request from that check, so a program that fails it makes no host request.
- **Version 1 includes the clock and ids.** Two required families, `clock.now` and `ids.mint`, joined the manifest before version 1 was released, so they are part of it. The engine reads no wall clock and mints no random id: a sleep's wake, a callback's expiry, a segment's pin without `firedAt`, every measured duration and an extraction's resource ids come from the host, so a recorded run replays to the same values. A host without them is refused before `segment.open`, naming the missing methods.
- **Version 1** (the first version on the wire). Relative to the contract as chunk 4A left it:
  - **`segment.open`** carries `hostFamiliesVersion`, and a host refuses a version it does not serve.
  - **`lookup.resolveActingUser`** answers `{ principal: { id, display? }, email? }` in place of a team user `{ id, email, name? }`. The principal is an opaque reference; `email` comes only from a host that has one.
- Before the contract was versioned, its changes were logged per chunk:
  - **Since chunk 3:**
    - **`segment`:** new. `open({ runId?, teamId, languageVersion })` answers `{ segmentId }`; `close({ segmentId })` answers `{ cost? }`. The segment's read memo, call ceiling and pin are host state.
    - **`adapters`:** the engine holds no live adapter. `resolve` answers the instance as data and an opaque id; `call({ segmentId, instance, method, args })` answers `{ result }` or `{ error }`. `credentialId` is gone (credential ids are run input). `resolveFileRef` is not callable (bytes stay on the host).
    - **Adapter failures:** an `adapter_error` carries the failure's `name` and `detail` (`{ status?, code? }`); adapter calls were never refused as `budget`; since 0.18.1 an adapter call carries `budget` and a host may answer `budget` (see Changes, "Within version 3").
    - **Priced calls:** every `llm.*` call and `files.resolveFileText` takes `budget` and answers `cost?`, or a `budget` refusal as data. Nothing priced throws `BudgetExhausted` across the boundary.
    - **`llm.transforms`:** `invoke` is the one call; a plugin's arguments, output and whether it is priced come from the snapshot.
    - **`llm.arbitrateEntities`:** answers `{ index, judgeUnavailable? }`; the `onJudgeUnavailable` callback is gone.
    - **`park.sink`:** a timer's `wakeAt` is an ISO string. The await park and its wake carry no closure (the engine re-checks itself).
    - **`park.callbacks`:** `mint`'s `expiresAt` is an ISO string.
    - **`control`:** `suspendWhen` is gone (a run's `suspendAt` input replaces it); the cancel gate's `reason` is gone from the boundary (the host reports it).
    - **`files`:** `resolveFile` is gone (imports resolve from the snapshot); `resolveFileText` takes a descriptor and answers text; `render` answers a descriptor.
    - **`lookup`:** `resolveActingUser` names the source instance and the event; the host asks the source for candidates itself.
    - **`locks`:** `acquire({ segmentId, names })` answers `{ token }`; `release({ segmentId, token })`. No lock holder crosses.
    - **`trace`:** new. `append({ segmentId, entries })` as the run goes.
  - **In chunk 4A:**
    - **Every call names its segment.** `segmentId` joins every request of `park.sink`, `park.callbacks`, `park.wake`, `park.bindings`, `control.cancel`, `files`, `llm` and `locks.release`; `adapters`, `lookup`, `locks.acquire` and `trace` already carried it. `control.cancel.cancelled` and `cancelledNow` take `{ segmentId }`; `park.callbacks.calls` takes `{ segmentId, callbackId }` in place of the bare id.
    - **The team is the segment's.** `teamId` is gone from `adapters.resolve`, `park.wake`, `park.bindings.*` and `lookup.resolveActingUser`; the host answers each for the team `segment.open` named.
    - **An instance is its resolution.** `adapters.resolve` answers the same `instance` for the same (`adapterType`, `credentialsId`, `constructionArgs`, `dryRun`) within a segment, and refuses a segment that is not open.
    - **A call lands when its body starts.** `park.callbacks.calls` answers only the calls whose body has started.
