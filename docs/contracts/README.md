# The contracts

The movement core speaks nine contracts. Eight are written down here with an integer version of its own, independent of the release tag and of the others, so an embedder, an adapter vendor or a second engine can say exactly what it speaks. The ninth, the language, is versioned by the release itself.

| contract | document | current | supported | deprecated | on the wire |
|---|---|---|---|---|---|
| catalog-snapshot | [catalog-snapshot.md](catalog-snapshot.md) | 3 | 3 | none | `contractVersion` on the snapshot |
| park-state | [park-state.md](park-state.md) | 4 | 1, 3, 4 | none | `version` on the state |
| host-families | [host-families.md](host-families.md) | 3 | 3 | none | `hostFamiliesVersion` on `segment.open` |
| adapter-protocol | [adapter-protocol.md](adapter-protocol.md) | 2 | 2 (minors 0–14) | none | `protocolVersion` on every request and the manifest |
| language-versions | [language-versions.md](language-versions.md) | the release | the release's compatibility key (0.18) | none | `languageVersion` beside every program |
| system-caller | [system-caller.md](system-caller.md) | 1 | 1 | none | none: an in-process interface |
| story-analysis | [story-analysis.md](story-analysis.md) | 2 | 1, 2 | 1 | `storyAnalysisVersion` on the analysis |
| run-trace | [run-trace.md](run-trace.md) | 2 | 2 | none | `traceVersion` on a recorded segment's `recording` entry |
| module-lock | [module-lock.md](module-lock.md) | 2 | 1, 2 | none | `lockVersion` in `lf.lock` |

- **Not a contract of its own:** [claims.md](claims.md) names the claims modules publish and the form of each value. [run-limits.md](run-limits.md) says what one segment may consume, and what holds a movement away from the network. [stranded-waits.md](stranded-waits.md) says what a host does with a wait whose record was deleted. [system-events.md](system-events.md) says what the unit `system` reports of a host's runs and waits, and the records door that feeds it. [platform-adoption-0.13.md](platform-adoption-0.13.md) lists what a host other than `listen-fire` adopts for 0.13. [modules-list.md](modules-list.md) says how a module is found by name: the entry the program reads, and what `add` and `update` do with it. [module-state.md](module-state.md) says what a module that keeps state declares, when a call gets it, its limits, where it is kept and the commands that show and delete it. [signing-in-with-a-key.md](signing-in-with-a-key.md) says what an operator sees when a module signs in with a private key, where a script puts the key, which modules are still sent one, and what an author and an embedding program do. [role-modules.md](role-modules.md) says what a module that fills a role declares, how listen-fire checks, loads and keeps it, and every refusal. [lent-connection.md](lent-connection.md) says what a module that declares `connect` is given: byte connections to the address in its settings, TLS, the limits, and when listen-fire closes a connection. [module-files.md](module-files.md) says which calls move a file's bytes, which files a call may read, the limits, and how listen-fire deletes the stored files nothing uses.
- **Part of the adapter protocol:** every core slot's methods, carried over the protocol's one transport (within adapter protocol 2): [store-slot.md](store-slot.md), [limiter-slot.md](limiter-slot.md), [models-slot.md](models-slot.md), [judge-slot.md](judge-slot.md), [files-slot.md](files-slot.md), [browser-slot.md](browser-slot.md) (also what a module gets from the host's browser), [wake-slot.md](wake-slot.md), [ocr-slot.md](ocr-slot.md) (also what a module gets from the host's OCR) [secrets-slot.md](secrets-slot.md) and [movements-slot.md](movements-slot.md).
- **This table is this release's.** A release states, contract by contract, the version it writes, the versions it reads, and the ones it will stop reading.
- **The table is held equal to the code.** `CONTRACTS` (`packages/engine-contracts/versions.ts`) is test-held equal to this table's integer rows, and each document's version line to its constant (`CATALOG_SNAPSHOT_VERSION`, `PARK_STATE_VERSION`, `HOST_FAMILIES_VERSION`, `MANIFEST_PROTOCOL_VERSION`, `SYSTEM_CALLER_VERSION`, `STORY_ANALYSIS_VERSION`, `RUN_TRACE_VERSION`, `MODULE_LOCK_VERSION`). The language row's key is held to `LANGUAGE_CONTRACT`, and its document's rule to both implementations.

## How a version moves

The rule mirrors the language's ([language-versions.md](language-versions.md)):

- **An addition a reader can ignore keeps the version.** A new optional field, or a new optional method or family, whose absence means what it meant before. The adapter protocol counts such additions as minors of its version (2.N): each names what hosts speak, such as a method a host may call. A module states a minor only for a host behaviour it relies on, never for a method it offers, and a host reads every minor up to its own ([Versioning](adapter-protocol.md#versioning)).
- **A change in meaning bumps it.** A field removed or renamed, a field whose meaning changed, a required field added, an answer reshaped.
- **A break lands as a conditional, never a fork.** The writer sends the new version; a reader that reads both branches on the version at the point of difference. Never a second reader, a second host interface or a second engine.
- **An unsupported version is refused at the boundary, loudly.** The refusal names the contract, the version it was handed and the versions it reads. It is never read as though it were the current version.
- **Deprecation comes first.** A version leaves the supported set only after a release that lists it as deprecated, and the CHANGELOG entry for the break names the contract, the version and why.

## Each document

Every contract document carries the same three things: its version on a line of its own at the top (`Version: N`), the JSON shapes as TypeScript-ish type blocks, and a "Changes" list, newest first.

## Conformance kits

A contract written down is a claim; a kit is how you check it. Each kit is data plus a runner, so it works against your implementation as well as ours.

### The host kit: recorded engine runs

A host recording is one entry into the engine as data: what it was handed, every request it made of its host in the order it made them, with the answer each got and the requests already answered when it was made, and how it ended. The format is the zod schema in `packages/engine-contracts/conformance/recording.ts`:

```ts
{
  kit: 'host';
  version: 3;                          // the recording format's own version (2 still reads)
  entry: 'run' | 'resume' | 'settleRace';
  input: RunInput | ResumeInput | SettleRaceInput;  // with its languageVersion
  methods: string[];                   // every host method the recorded host served
  requests: Array<
    { family: string; method: string; args: unknown; after: number[] } &
    ({ answer?: unknown } | { error: ThrownError })
  >;
  result?: unknown;                    // exactly one of result and failure
  failure?: ThrownError;
}
```

- **`family` and `method`** are a manifest family and one of its methods (`park.sink` and `commitTimerPark`). `args` is the method's one request object, `answer` its answer (absent from a method that answers nothing), `error` what the host threw (a method that throws rather than rejecting is recorded the same way).
- **`after`** lists the requests, by index into `requests`, the host had already answered when this one was made, less those another of them implies (one answered before a listed request was made). In a run with nothing concurrent it is the request before.
- **`version`** 3 retired the `callbackBody` entry with callbacks (0.13). A reader reads a version 2 recording unless it records a callback body, which it refuses by name.
- **`methods`** matters because a host may leave out an optional family or method, and the engine behaves differently without it (no park sink: a run that parks raises). A replay serves exactly these.
- **Time and ids are answers.** The engine reads no clock and mints no id of its own (`clock.now`, `ids.mint`, [host-families.md](host-families.md)), so a recording holds every instant and id the entry used.
- **An error** is the error envelope, `ThrownError` (`{ class, code?, message }`), defined with the three classes the engine branches on under "Failure" in [host-families.md](host-families.md#conventions). A replay rebuilds those three as themselves and throws any other as an `Error` under its recorded name.

**Replaying.** An engine under replay is handed the recorded input and a host that answers from the recording. It conforms when:

- every request it makes has a recorded counterpart: the earliest recorded request not yet served with the same family, method and canonical args (keys sorted, undefined dropped);
- a request is served only once every request in its counterpart's `after` has been served. A request made sooner than the recording made it waits for those; concurrency is allowed, and branches may interleave differently from the recording. Equal requests answered alike are interchangeable: when two concurrent branches make the same request in the other order, the one answered first takes the earlier slot, and the other may take the later slot without waiting on what the later slot was recorded after. A request that waits on one the replay never makes (the engine waits for its answer before making it) is a causal reordering: once the replay has made no progress for two quiet spells, it diverges, naming both requests;
- every recorded request is made;
- it ends the same way: the same result as canonical JSON, or a failure with the same class, code and message.

A divergence over a request with no recorded counterpart also carries that request in full (`unmatched` on the verdict). The first divergence is named: the request with no counterpart and the nearest recorded one, the request reordered and the one it waited on, the recorded request never made, or the path where the results first differ. The rules are `packages/engine-contracts/conformance/replay.ts`.

**Replaying a recording against your engine or host.** A recording is one line of JSON, and each line replays on its own.

- To test an engine: hand it each recording's input and a host built from `RecordedConversation` (it answers by the matching rule), then judge with `verdictOf`.
- To test a host over a wire: serve `POST /host/<family>/<method>` with the request object as the body, and answer `{ "answer": … }`, `{}` for a method that answers nothing, or `{ "error": { class, code?, message } }`, always with status 200: a host's thrown error is an answer, carried in the envelope. A request the recording lacks, or one made out of its order, answers 409 `{ "divergence": "…" }`. Transport failures are not modelled, and the double does not advertise the methods it serves: both halves are built from the recording's `methods`.

**Recording your own host.** Wrap any `EngineHost` with a recorder: it hands the engine and the host each other's own values, keeps JSON copies, and refuses a request or answer JSON cannot carry, and any request made after the entry ended. The recording and replay rules are `packages/engine-contracts/conformance/`.

**What proves the host contract here.** The language's proof is the engine package's shim tests (the Rust engine run through its shim against a host, `packages/movement-engine`), `apps/cli`'s slot conformance (`slot_conformance.test.ts`, every slot module held to the same cases over the wire) and its run-host contract (`run_host_contract.test.ts`, the host `listen-fire` itself provides). The recorded-run harness, with its corpora, its HTTP host double and its re-harvest command, is a host's own proof and belongs to the host that records them: [lf-platform](https://github.com/listen-fire/lf-platform) has one, under `apps/api/src/services/movement_engine/conformance/`.

### The language kit: checked programs

Every program the test suites check, with its catalog snapshot, language version and full diagnostics. The corpus and its tools are lf-platform's: in an lf-platform checkout, `pnpm language:conformance <checks.json>` replays a corpus against the checker, ours or your own, and `pnpm checks:corpus` assembles ours into `target/checks/checks.json`, because the repository pins each program by a hash of its text and the text lives in its test. The tools' guide is in lf-platform, `packages/legacy-lang/conformance/README.md`.

### The adapter kit

A vendor's server is run through the adapter protocol with `listen-fire` itself (`listen-fire check`, `listen-fire catalog`, `listen-fire run --webhook`, `listen-fire serve`) against [`examples/lf-acme`](../../examples/lf-acme): see [Build your first adapter](adapter-protocol.md#build-your-first-adapter).
