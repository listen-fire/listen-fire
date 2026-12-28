# The run trace

Version: 2

The run trace is what the engine tells its host about a run as it goes, over the `trace.append` request ([host-families.md](host-families.md)): held until the engine next asks the host for something, or a statement at a time for a host that asks for that ([The hand-over](#the-hand-over)). A host that asks for step recording also learns where each step is written, and if it asks, what each step set or saw. A debugger reads it to step through a run line by line.

- **The option:** `RunInput.recording` (`packages/engine-contracts/run_input.ts`; the Rust engine's `SegmentInput.recording` and the embedding's `RunInput::recording`). The host passes it on every entry of the run: the first segment, each resume and each race settlement.
- **The type:** `MovementTraceEntry` (`@listen-fire/engine`'s `public/trace.ts`).
- **Produced by:** `crates/movement-engine/src/trace.rs` and `crates/movement-engine/src/recording.rs`.

## Versions

- **The version is an integer**, stated at the top of this document and held by `RUN_TRACE_VERSION`. It is written as `traceVersion` on a recorded segment's opening `recording` entry. A trace with no recording option carries no version: it is the trace as it was before this contract existed.
- **Refusal:** a reader handed another version refuses it by name.
- **A reader skips no kind:** an unknown kind is refused by name. So a new kind of entry bumps the version, as does a member removed or renamed, or one whose meaning changed. A new optional member keeps it.

## The option

```ts
interface Recording {
  level: 'none' | 'places' | 'values';
  maxTextChars?: number;     // default 2,000 (UTF-16 units)
  maxListItems?: number;     // default 20
  maxIterations?: number;    // default 20
  maxValueBytes?: number;    // default 262,144 (256 KB), the run's
}
```

- **Absent:** the trace exactly as it was before recording existed. Every entry keeps its members in their order, and the host gets the same `trace.append` requests as it does at any level. A host in another repository refuses kinds it does not know, so a new kind appears only when a host asks.
- **`none`:** today's kinds only, with no place and no address. Each loses the members that carry the event's or a connected system's data (below).
- **`places`:** `none`'s entries, each with its place and address, and the kinds a debugger steps through. No entry carries a value.
- **`values`:** `places`, with what each step set or saw (capped), and today's members kept whole.

### What `none` and `places` strip

Below `values`, no data from the event or a connected system is in the trace at all. Each of today's kinds is still emitted, so its count and the number of requests stay. These members are left out, absent rather than null:

| kind | left out | kept |
|---|---|---|
| `ai` | `prompt` | `hasValue`, `tier`, `model`, `effort` |
| `field_miss` | `available` | `binding`, `field` |
| `extraction` | `files`, `reply`, `retried`, `entities`, `coerced` | outcomes, counts, timings, model, tier and effort, `cache` |
| `read` | `name`, `contentType`, `detail` | `chars`, `unreadable` |
| `plugin` | `url`, `fields`, `outcome` | `plugin`, `durationMs`, `chars`, `returned` |
| `warning` | `message`, but for `RUN_PAUSED_COST_CAP` | `code` |
| `gate`, `block`, `chunks`, `random` | nothing | everything |

A 0.17 engine never writes an `ai` entry. The kind stays in the contract so that runs recorded by earlier releases can still be read.

## Places and addresses

```ts
interface TracePlace { file: string; line: number; col: number }
```

- **At `places` and `values`, every entry made inside a statement** carries `address` and `place` after its own members.
- **`address`** is the statement's lexical address, as a park encodes it: `s i` the i-th statement of a body, `b k` an `if` arm or a parallel arm, `i j` a fan-out's j-th iteration, `c k` the body a statement's k-th call runs. It is stable across segments.
- **`place`** is where the statement's text starts, 1-based, its column in UTF-16 units. A gate's is its condition's start.
- **`file`** names the file by its text: `sha256:` and the lowercase hex SHA-256 of the text's UTF-8 bytes. It is the name `park.sources.save` gives a library's text, so it survives a rename. Each recorded segment opens with a `recording` entry that lists each file once, with the import path it is linked at.

## The entries

Today's kinds keep their members. Recording adds members after them, and the kinds below. Each value is a `RecordedValue`.

```ts
interface RecordedValue {
  value: unknown;                          // plain JSON, capped
  cuts?: ({ at: string; chars: number } | { at: string; items: number })[];
  unrecorded?: string;                     // why there is no value (a function, say); value is then null
}
```

- **A cut** is stated beside the value, never marked inside it. `at` is an RFC 6901 pointer into `value`, and `chars` or `items` is how long the text or list there was. A text is cut back to a whole character at or under `maxTextChars`. A list keeps its first `maxListItems`.
- **A record** is recorded whole where it can be: its fields, and one key per edge holding what landed there as a list. Some records have no whole form. A record of a connected system (the event, a record a walk landed on) has its fields read one at a time through its system. A record can also reach itself through its edges, or have a field and an edge of one name. Such a record is recorded as its own fields, its edges left out. For a connected system's record, its own fields are the fields its type declares readable, by name, from the data its system answered with it. Any other key its system sent is never recorded (an id, a token): a program cannot read it. A record whose type declares no fields (none in the schema, or undescribed) is `unrecorded`, never guessed at. The caps apply as to any value. Where a record has no fields in hand either, it is `unrecorded`.

```ts
// A recorded segment's first entry.
{ kind: 'recording'; traceVersion: 2; level: 'places' | 'values'; files: { file: string; path: string | null }[] }
// A statement starts.
{ kind: 'statement' }
// A name was bound; `value` at values.
{ kind: 'assign'; name: string; value?: RecordedValue }
// A function was entered. `frame` is the address of the body it runs (`s0.c0`).
{ kind: 'call'; callee: string; frame: string; args?: Record<string, RecordedValue> }
// A function returned to its caller. A call that threw has none.
{ kind: 'return'; callee: string; frame: string; value?: RecordedValue }
// A write: its outcome, where its stored record sits in the segment's `writes` (absent when none was
// stored, a failed write), the graph the run built that it went into, each field's mode as written, and
// at values what it wrote or why it failed. `refused` names the kind a system refused it with, where the
// write's `else (why) { … }` handler took the refusal.
{ kind: 'write'; outcome: 'landed' | 'not_landed' | 'failed'; refused?: string; writeIndex?: number; into?: { name: string; path: string[] };
  modes?: Record<string, 'fill' | 'append' | 'append-missing'>; values?: RecordedValue; error?: RecordedValue }
// A `fire` asked the host to start a run of `function` (as the declaring file names it): the run it
// started (absent in a dry run, which asks nothing), and at values the arguments, in parameter order.
{ kind: 'fired'; function: string; run?: string; arguments?: RecordedValue[] }
// Where a thrown failure first left a statement: once per failure.
{ kind: 'failure'; code: string; message?: RecordedValue }
// The run parked at this statement (a sleep, an await, an until, the cost cap): it waits for a wake.
{ kind: 'parked' }
// How many steps the segment recorded without their values: its last entry.
{ kind: 'values_left_out'; steps: number }
// One draw at random, under any recording option: the run's seed, the draw's place and its
// answer. The place is `at`, the address of the statement the call is in, written as `address`
// is, and `draw`, the call's order among that statement's draws, from 0: the seed and the place
// fix the answer. A shuffle's or a sample's answer is the place each member came from in the
// list it was given, so no member's data is here.
{ kind: 'random'; call: 'Number.random' | 'List.shuffle' | 'List.sample'; seed: number | null; at: string; draw: number; answer: number | number[] }
```

- **A park is `parked`, from `places` on.** With no recording option, and at `none`, a park is the `gate` with outcome `false` it has always been, though no condition was tested. From `places` the `gate` is replaced by `parked`, placed at the statement that waits, so a reader is never told a condition was false where none exists.
- **A `write` names its record, from `places` on.** `writeIndex` is the position of the write's stored record in the `writes` list of the segment the entry is in: the list the result carries, in program order, and the number a write's provenance cites (`{ kind: 'write', write }`, `origin.writeIndex`). It is a position, not data, so it appears at `places` and `values`; with no recording option, and at `none`, the entry is as it was. A write that stored no record (a failed one) has none, and takes no number from the next. **The index space is the segment's.** A run that parks and resumes has a `writes` list per segment, and a resumed segment's starts again at 0, so a reader joins an entry to the record in the same segment's list, never across segments. Writes of concurrent branches are listed by branch, not by when they landed, and the entry says the position the list has: the engine renumbers it when it hands the entry over.
- **A `write` into a graph the run built names it, from `places` on.** `into` is the binding the write's path starts from (`name`: `bag` in `write bag-[:entries]-> { … }`) and the edges the path walks from it, in order (`path`: `["entries"]`). A write that updates a landing of such a graph in place (`write h { … }`, `h` a landing on one of its edges) names that landing, with an empty `path`. It is a name, not data, so it appears at `places` and `values`, and the value budget never drops it. It is present only where the write's record went into the run's own graph: never on a write to a connected system (one through a built node's edge onto a record a system holds included), nor on a failed write. A path that starts from an expression (`m.k-[:entries]->`) has no `into`: the trace does not guess at the graph an expression held. The `name` is the binding in scope where the write is written, so a function's write names what the function captured. `outcome` stays `not_landed`: nothing reached a system. With no recording option, and at `none`, no `write` entry is traced, except one for a refused write its handler took (next).
- **A refused write its handler took is traced under every recording option.** Say a module refuses `write deal { Stage: "Closed" } else (why) { … }` as `LegalHold`, a kind `Deal` declares. The trace gets one `write` entry, `{ kind: 'write', outcome: 'failed', refused: 'LegalHold', … }`, with no recording option too, as a `block`'s `pages` is: `listen-fire runs show` reads it, and a host records nothing by default. It has no `writeIndex` (nothing was stored), and at `values` its `error` is the host's message, as any failed write's is. Only a write with a handler makes one, and a member past `maxIterations` traces none, with no recording option too (the cap is then its default, 20). A refusal no handler takes is the failed write it always was, traced from `places` on, with no `refused`.
- **Write provenance names its file, from `places` on.** A `literal` origin in a write's field provenance carries `file`, the same `sha256:` name a `place.file` has, beside its `span`: `{ kind: 'literal', file, span }`. It tells a value set in an imported library from the root file's, whose lines are the same numbers. With no recording option, and at `none`, the origin is as it was, with `span` alone.
- **On today's kinds, at `values`:** a `gate` gains `reads`, each name its condition read with its value. A `plugin` gains `args` and `result`. A traversal's `block` gains `recorded` (at `places` too: how many iterations the trace follows) and `landed` (those iterations' records).
- **A walk read a page at a time says how many pages, under any recording option.** A traversal's `block` carries `pages` when its head read a module that pages (`iterateRelatedPage`): how many pages the head asked for, its hops together. A head that read no page, every module answering in one call, has none. It is a count, not data, so it is there at `none` too, and the value budget never drops it. With no recording option it is absent, the trace as it was. It is how a reader sees that a walk the engine limits stopped early: fewer pages than the edge holds.
- **The fired function is entered with a `call`, at `values` only.** No statement calls the function a listen fires, so its segment's trace opens, after `recording`, with a `call` whose `frame` is `""`, the run's own body, and whose `args` name its parameter with what it was handed (the event, an arrival's landing, a payload). It has no address and no place: no statement makes it. No `return` answers it. Only a run's first segment has it; a resumed segment continues inside the function. Below `values` it is not traced: a `places` trace is as it was.
- **A block binds its names per iteration, at `values` only.** Each name a block's head binds (`n` in `monster-[n:Lair]-> { … }`, each hop's alias) is an `assign` at the start of each iteration the trace follows. Its address is the iteration's (`s0.i1`), and its place is the block's. It comes before the iteration's statements, and carries the record. Below `values` it is not traced. A name bound only while a walk's `WHERE` or `ORDER BY` judges each record is never in the program's scope, so it gets no entry.
- **A `map` member** traces no `call`: it is an iteration, as a walk's is.
- **A collection function binds its parameters per member, at `values` only.** Each parameter of the function `map`, `filter`, `reduce`, `List.groupBy`, `List.keyBy` or `sort` calls per member (`e` in `map(xs, (e) => { … })`; `reduce`'s carried value too) is an `assign` at the start of each member the trace follows, as a block's names are. Its address is the member's (`s1.c0.i0`), and its place is the statement's. It comes before the member's statements, and carries the value. The caps apply: a member past `maxIterations` gets no entry, and a value the budget refuses leaves the entry its place and counts one step left out. Below `values` it is not traced.
- **A collection built-in counts its members, from `places` on.** `map`, `filter`, `reduce`, `List.groupBy`, `List.keyBy` and `sort` by a function each trace a `block`, as a walk does: `root` is the built-in as the program writes it (`map`), `positions` how many members it ran, and `recorded` how many of them the trace follows (at most `maxIterations`). A member past the cap traces nothing, its writes included, so `positions` is how a reader knows what it does not see. Its address is the op's own (`s1.c0`), whose members are `s1.c0.i0`, `s1.c0.i1`, and so on. Its place is the statement's. It comes before its first member's entries. It has no `landed`: each member's value is its parameter's `assign`. With no recording option, and at `none`, it is not traced, and it never asks for a `trace.append` of its own (below).
- **Parallel arms** keep their own addresses, under `b k`. Their entries are spliced into the run's trace in arm order.

## Caps

- **Iterations:** an entry whose address passes an `i j` step with `j` at or past `maxIterations` gets no address, place or value. The new kinds are dropped there. Today's kinds are emitted as they always were.
- **The value budget is the run's:** each entry's values are admitted whole or not at all, against `maxValueBytes` of their JSON text. A refused entry keeps its place and counts one step left out. The segment's last entry then says how many, as `values_left_out`. A park carries what the run had spent (`recordedValueBytes`, [park-state.md](park-state.md)).

## The hand-over

The run's input says when the entries reach the host (`RunInput.traceHandOver`, the Rust engine's `SegmentInput.traceHandOver`), on every entry of the run:

```ts
traceHandOver?: 'held' | 'eachStatement';   // default 'held'
maxHeldTraceEntries?: number;               // default 256, a whole number from 1
```

- **Held, the default.** The engine keeps the entries each statement traced. It hands them all over in one `trace.append` at the first of:
  - just before it sends the host any other request: a read, a write, a wait, a model call, a log line. The ask whether the run was cancelled is the one exception;
  - just before the members of a collection function or the arms of a `parallel` start, since they may ask the host side by side;
  - when the kept entries reach `maxHeldTraceEntries`;
  - as the segment ends: a completion, a park or a failure.
- **`eachStatement`.** After each statement that traced one of today's kinds, in one `trace.append`, and once more as the segment ends. This is the hand-over before holding existed. A host that shows the trace to a person while the run goes asks for it.
- **The same entries either way.** Every entry, in the same order, with the same members. Only the number of requests changes: a run of three `if`s, a read, two `if`s and its end makes three `trace.append`s, then the read, then two more with `eachStatement`; held, it makes one `trace.append`, then the read, then one more as the segment ends.
- **Awaited before the request it precedes.** The engine waits for the `trace.append`'s answer before it sends the read or write it precedes. So a host that stores the entries before it answers has stored them before it serves that request.
- **What a held trace can lose.** An engine that dies without ending its segment loses the entries it still held: up to `maxHeldTraceEntries`, where after each statement it lost at most one statement's.
- **The request is unchanged.** A host written for the hand-over after each statement reads held entries unchanged: it gets fewer, larger requests.
- **What a member or an arm holds** is held until it joins, under either setting, as before.
- **Refused:** a `traceHandOver` of another value is declined, `trace_hand_over_unknown`; a `maxHeldTraceEntries` of 0, `max_held_trace_entries_zero`.
- **Recording asks for no request of its own.** A statement whose new entries are all of the kinds recording adds asks for no `trace.append`. A collection built-in's `block` counts as one of them. They go with the next hand-over of today's kinds, or as the segment closes. So a host gets as many requests as it did before it asked to record.

## Changes

- **Version 1:** the recording option, its three levels and caps, places and addresses, and the kinds `recording`, `statement`, `assign`, `call`, `return`, `write`, `failure`, `parked` and `values_left_out`; write provenance's `file`; a `write`'s `writeIndex`.
- **Still version 1, no kind or member added:** at `values` only, the fired function's `call`, with frame `""`, and a block's names as `assign` entries at each iteration's address; a record with no whole plain form recorded as its own fields (a connected system's, as its type declares them), where it was `unrecorded`. A `places` trace is unchanged.
- **Still version 1, one optional member added:** a `write` into a graph the run built carries `into`, from `places` on; at `values` only, a collection function's parameters as `assign` entries at each member's address. A reader that does not know `into` loses nothing it read before.
- **Still version 1, no kind or member added:** from `places` on, a collection built-in's `block`: its name as `root`, its members as `positions`, and `recorded`. A reader that knows a walk's `block` reads it the same way.
- **Version 2 (the `fire` statement):** the kind `fired`, from `places` on, its `arguments` at `values` within the value budget. A new kind, so the version moves: a version 1 reader refuses it by name.
- **Still version 2, one optional member added (0.17.1):** a `write` its refusal handler took carries `refused`, the kind, under any recording option. Only a program that writes `else (why) { … }` makes one, so no earlier trace changes. A reader that does not know `refused` still reads a write that did not land.
- **Still version 2, one optional member added:** a traversal's `block` carries `pages` when its head read a module a page at a time, under any recording option. A reader that does not know `pages` loses nothing it read before.
- **Still version 2, one kind added (unreleased):** `random`, under any recording option. Only a program that calls `Number.random`, `List.shuffle` or `List.sample` makes one, and no earlier release reads such a program, so no earlier trace changes and a reader of version 2 meets it only with the release that writes it. That is why the version stays, against the rule that a new kind moves it.
- **Still version 2, no kind or member changed (unreleased):** the trace is held until the engine next asks the host for something, and `traceHandOver: 'eachStatement'` restores the hand-over after each statement ([The hand-over](#the-hand-over)). Every entry and its order are as before; only the number of `trace.append` requests falls.
