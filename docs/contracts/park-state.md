# The park state

Version: 4

When a flow parks (on a timer, an await or a limit), the engine writes everything a resume needs to rebuild the scopes the leaf was parked in as one JSON value, `ParkedScopeState`. A host stores it, through `park.sink` ([`host-families.md`](host-families.md)), and hands it back byte for byte on resume. **A host never reads inside it.** The contract an embedder serves is the persistence `park.sink` describes; this document is the value it persists, which engines read.

- **The type:** `ParkedScopeState` and its descriptors (`packages/engine-contracts/park_state.ts`).
- **Written and read by:** each engine its own version. The TypeScript engine (`movement_engine/serialize.ts` and the resume path in `run.ts`) runs the platform's earlier integer-pinned languages and writes and reads version 1. The Rust engine (`crates/movement-engine/src/park.rs`, `resume.rs`, `code.rs`) runs the language of this repository's releases and writes version 4, reading 0.13's version 3 too (0.12's wrote 2). Neither reads the other's: a run never changes engine, so its parks never do.
- **Tied to the pin:** a state is read against the exact source and language version its run is pinned to (`trigger_run.movement_version_id`; a version row is never changed, an edit mints a new one). Addresses are re-read against that program, and in version 2 so is every piece of code the state names. The libraries the run linked are pinned by the state itself (`libraries`): a resume reads them from there, never from what the team has saved since.

## Versions

- **The version is an integer**, the state's own `version` member; `PARK_STATE_VERSION` is the current one, 4. This release writes versions 1 and 4 and reads 1, 3 and 4, each on its own engine ([the index](README.md)). A version 3 state is 0.13's: it reads as version 4 unless it holds a `lazy` walk, which the engine refuses by name (`this run paused holding a \`lazy\` walk (park state 3); \`lazy\` is retired in 0.14, and this engine resumes no run paused holding one`). A version 2 state is 0.12's: its awaits parked on keys no 0.13 host wakes, and the engine refuses it by name (`this run parked under listen-fire 0.12 (park state 2); this engine resumes park states 3 and 4`). A state of any other version, or one that names none, is refused before anything is rehydrated from it (`refuseUnsupportedParkStateVersion`): every writer has always stamped the version.
- **What bumps it:** a change a current reader would misread. A descriptor removed or renamed, a member whose meaning changed, or a member a resume cannot do without. An optional member whose absence means exactly what a park written before it meant keeps the version: every park written before it still reads.
- **How a break lands:** the engine writes the new version and reads both, branching on `version` at the point of difference, for as long as a parked run written under the old one may still be waiting. The old version's fixtures stay in the engine corpora and must resume.
- **Why version 1 still holds.** Five members were added after version 1 was first written: `presenceBind`, `until`, `frames`, `suspended` and `journal`. Each is optional, and its absence means what a park written before it meant: no presence marker, a plain sleep, an address that never left the movement's own body, an ordinary park, nothing to replay. The readers treat each that way (`state.frames ?? []`, `state.journal !== undefined`, `state.until === true`, …). So every version 1 park written before them is read correctly by the current reader, and the version did not move.

## The shape

The shapes are TypeScript-ish: `x?: T` may be absent. The versions differ in how they carry code (`ParkedCode` in `park_state.ts`: `CodeAsTree` for 1, `CodeByPlace` from 2), in `libraries` (from 2), and in a run's waits and an await's captured values (3), and in holding no `lazy` walk (4); every other member is the same.

```ts
interface ParkedScopeState {
  version: 1 | 2 | 3 | 4;
  address: string;                   // the parked statement's lexical address (`s0.b1.s0`): the resume's entry
  bindingName: string | null;        // what a step-past resume binds the answer to; null for a value-less statement
  scopeChain: SerializedScope[];     // root first: the bindings feeding the parked statement (the innermost body's, when `frames` is present)
  presenceBind?: boolean;            // added: `expired = await sleep(…)` binds `true` at wake
  until?: boolean;                   // added: an `await until(…)` timer park, resumed by re-entering
  frames?: SerializedFrame[];        // added: the bodies the address passes into, outermost first
  suspended?: true;                  // added: an engine-initiated suspension, re-run on resume
  journal?: SerializedCallEvent[];   // added: the parked statement's finished calls, replayed on re-run
  libraries?: ParkedLibrary[];       // version 2: every library the run linked, pinned
  captured?: BindingDescriptor[];    // version 3: an await on a wait, what its WHERE read of the run when first reached, in hole order (each a `value` or `recordValue`)
  eventWaits?: ParkedWaits;          // version 3: the trigger's record's waits
  recordedValueBytes?: number;       // the bytes of recorded step values the run had spent (run-trace.md); absent: none
  randomSeed?: number;               // the seed the run draws at random from; absent: it had drawn nothing
  heldTypes?: 1;                     // every name held outside a file's own scope that needs one carries `declared`; absent: some does not
}

type ParkedWaits = Record<string, string>;   // version 3: by edge, the wait's id (a record already gone has one opened without a key)

type ParkedLibrary =                 // version 2
  | { path: string; source: string } // its text, where the host keeps no source store
  | { path: string; hash: string };  // the hash the host's `park.sources` keeps its text by

interface SerializedScope {
  bindings: Record<string, BindingDescriptor>;
  id?: number;                       // added: its number, when a closure holds it by reference
  parent?: ScopeLink;                // added: with `id`, the scope it is nested in
}

type ScopeLink =                     // where a closure's scope is (body closures hold it by reference)
  | { kind: 'scope'; id: number; parent?: ScopeLink; bindings: Record<string, BindingDescriptor> }
  | { kind: 'scopeRef'; id: number }
  | { kind: 'file'; file?: string };

interface SerializedCallEvent {
  index: number;                     // the k-th call the statement made
  value: BindingDescriptor | null;   // what it handed back
  next: number;                      // the statement's call count after it
  key?: string;                      // added: a call a walk's WHERE or ORDER BY made, by its callee and what its arguments name
}

type SerializedFrame =
  | { kind: 'call'; index: number; next: number; callee: string; journal: SerializedCallEvent[]; scopeChain: SerializedScope[] }
  | { kind: 'member'; index: number; next: number; member: number; op: CollectionOpExpression | { span: Span }; journal: SerializedCallEvent[]; scopeChain: SerializedScope[] }
  | { kind: 'arm'; arm: number; body: ClosureExpression | CodePlace };

// Version 1 carries code as its syntax tree (a closure's `closure`, a lazy walk's
// `head` and `mapping`, a `localShape`'s `declaration`, a frame's `op` and `body`);
// version 2 as its place in the pinned program, an op as its span.
type CodePlace = string;             // an AST path: `/statements/2/body/0/value/closure`, `@lib~1deals/statements/0`
```

`BindingDescriptor` is a tagged union, one variant per kind of value a scope can hold: `event`, `instance`, `handle`, `extractRoot`, `extractPosition`, `sourcePosition`, `resource`, `blockMeta`, `positions`, `tuple`, `closure`, `value`, `recordValue`, `shape`, `localShape`, `movement`, `fileClosure`, `shapePosition`, `nodePosition`, `nodeRef`, `handleRef`, `lazyWalk` (versions 1 and 3 only) and `opaque`. Each variant's members are in `park_state.ts`. Three rules govern them:

- **Edge order in a stored copy plan is not significant (Henry, 2026-10-14).** A graph spread's copy plan (`{ fields, edges }`, as a parked closure holds it) names its edges in whatever order the engine wrote them: the TypeScript in declaration order, the Rust engine in sorted order. The park is otherwise byte-equal across engines; here only the SET of edge names (with each edge's own plan) is the contract, so a state parked by either engine resumes on either.
- **Data is carried as data.** A value, a record's fields, and a file descriptor (`FileRef`, never its bytes) are plain JSON. A data payload is never read as a binding, whatever keys it carries: only a descriptor's own tag makes one.
- **A file is said to be one.** A file the run held parks as its descriptor, and the descriptor that carries it says it is a file: a value's `{ kind: 'file', file }` (a `ValueDescriptor`, so a value holding a file parks as `recordValue`), a resource's `fileRef` slot, and, beside a record's `fields`, `fileFields` — each field that holds a file, as its value descriptor. A resume makes those files again and nothing else: a `data` payload, or a field no `fileFields` names, is data whatever keys it carries, `__brand: "FileRef"` included. A park written before files were said to be holds a file as plain data, and resumes it as data.
- **One thing is written once.** A run-built node, and a write handle, held in two places (two names, a closure's capture, a record's `-[:@old]->`) is written the first time and referenced after (`nodeRef`, `handleRef`), so a resume holds one: an in-place write through one name is read through the other. A node is numbered as it is written (`id`); a handle only when a second sighting needs it, its first descriptor then carrying the `id`, so a state holding each handle once is written as before.
- **Live things are carried as identities.** An adapter instance is its type, credential name and construction config, re-resolved on resume, and its schema is fetched afresh. A stored traversal is its recipe (head, captured scope, mapping), walked again when read: a run that parked for a day sees the source as it is now.
- **Code is carried as a name, or as its place in the program (version 2; version 1 carries its syntax tree).** A shape or movement declared at file scope is its name, found again in the re-parsed program — in the library its `file` names, when it is a library's. A closure bound at a file's top level is its name (`fileClosure`), found again in that file: it holds its file's scope by reference, so neither its body nor that scope is written. A closure's body, a kept walk's head and mapping, a body-local declaration and a run-time arm are their AST path: a JSON Pointer through the parser's tree of the file that wrote it, a library's behind its escaped path (`@lib~1deals/statements/0/body/1/value/closure`), read again through a call nested in an expression from its slot's text (`…/nested/<start>-<end>/value/…`). A movement read as a value is its declaration's path. A collection op is its span, found among the calls its statement makes (its expressions' nested calls included). The pin keeps the root program's text, and `libraries` every library's, so each place holds the code that parked; a place that holds no such code fails the resume, naming it.
- **Libraries are pinned by the park (version 2).** `libraries` lists every library the run linked, not only those its parked code names: a run reads one program, so a branch's export or a member's answer written in one segment means the same code in the segment that reads it. A resume sets these texts in place of the team's saved files before it checks the program. With a host that serves `park.sources` ([host-families.md](host-families.md)), each is named by the hash the store keeps its text by, one stored text shared by every park and run that names it; without one, the park carries the text.

**A held name says where it was declared and its type.** The engine writes `declared` and `heldTypes` at every park, from the `bindings` list of the check answer; a host never writes or edits them. Each descriptor a scope holds by name (a chain's scope, a frame's, a closure's capture or the scope it holds; never a file's own scope, which a resume makes again from the program) may carry `declared`:

```ts
interface HeldDeclaration {
  file?: string;                     // the library it is declared in, as `libraries[].path` names it; absent: the program run
  at: [number, number];              // the line and column of its name, as the checker's answer keys its `bindings`
  type?: { field: unknown } | { live: true };  // its written type when the run parked; absent: the checker wrote none
}
```

A walk's hop aliases are declared where the walk's head starts, and a closure's own name inside its body where the closure is written, as the checker keys them. A name a resumed run still holds keeps the `declared` it was saved with, type included, whatever the resumed check makes of that line; a name bound since takes this check's type. Two kinds of held name need no `declared`, carry none, and count for nothing: a file's own binding of a kind a resume makes again from the program (a function, a node declaration, a connected system, an import) copied into a flat scope (the scope an arm that names a function runs over, a function's flat capture); and the return slot `#return`, where the program binds no name spelled so (a backtick-quoted parameter can be; then it counts as unknown). A nested call's hidden name is never held: a nested call that waits is refused. A file's plain value copied into a flat scope is not one of these: the copy is saved and read back, so it carries the `declared` of the file level assignment. `heldTypes: 1` says every other held name carries one, so a resume reading a state with it MAY treat a name saved without `declared` as one it makes again from the program (a reader cannot tell which of the two kinds a name was); a `declared` that does not read is unknown, and a saved `type` this release cannot read counts as not saved (the whole text check applies where code ahead names the value). A resume may then check the run by the saved types; without it, the run is checked as it always was. A name a library's code declares is keyed in that library wherever its code runs (an arm of the root's `all` included).

What a `fire` sends another run (its arguments) carries no `declared` at any depth, and a run started from arguments reads none out of them: the places name the firing run's text, which need not be the fired run's. The fired function's parameters are declared by its own text as it binds them.

A `handle` and a `sourcePosition` descriptor carry `waits?: ParkedWaits` (version 3): the waits opened on the record's edges since it entered the run, which an `await` on it reads after the resume.

Members added to a descriptor after it was first written are optional in the same way as the five above (`fieldOrder`, a node's `id`, a landed edge's `landing`, a node's `landedOn`: the edge of a run-built node it landed on, which lets `write e { … }` update it in place after the resume; `fileFields` on a node, a shape position and an extraction's emission; a `sourcePosition` read's `instance`: the identity of the system the record was read from, which a resume rebinds the read from, since a record a library returned names a connection the root program's scope does not hold — absent, the read is rebound by `instanceName` in the root program's scope, as before; a `sourcePosition`'s `declaredType`: the record type the program reads the record as, the type its edge lands on, where its module stamped another, which a walk off it is counted by and a list field its module left out is filled by — absent, the record is read by its stamp, as before; a `sourcePosition`'s `unknown`: the fields its module said it could not read when the record arrived, which a read never fills — absent, none). Spellings a park written earlier still carries are read too (a file source's `ownerAdapterType`, a landing's `landingShape`, a resource's unbranded `fileRef`). A descriptor's `__brand: "FileRef"` is written as its spelling, and no reader branches on it.

## Park reasons

Beside the state, a host records why a leaf waits. The core owns three reasons: `timer`, `await` and `limit` (`CORE_PARK_REASONS`). Any other reason is a unit's own, carried as an opaque string.

## Changes

- **Version 4, unchanged (unreleased):** a run parked inside a fold whose answer is its last carried value (`reduce`, `List.indexFold`, `List.reduceRight`, `List.foldUntil`, `Number.range`) saves that last carried value, and each member before it as answered with nothing kept. A resume reads past those members. No member is added: the park of a fold in 0.18.2 wakes under this release, and a park of this release wakes under 0.18.2, which also reads past a member kept as answered with nothing.
- **Version 4, unchanged (unreleased):** `key` on a journal's call event. A function called in a walk's WHERE or ORDER BY is called once per record, and a run paused there reads the walk again when it comes back, maybe in another order. So such a call's answer is kept under its callee and what its arguments name (a stored record by its address), and handed back only to a call under the same key: a record new since the pause has its call made, and an answer whose record is gone is handed to no other. Optional: an ordinary call carries none and is handed back by `index`, as before.
- **Version 4, unchanged (unreleased):** `randomSeed`, the seed a run draws at random from, so a resume draws from the seed the run began with, whatever seed its host hands the segment. A draw is fixed by the seed and its place in the program, so nothing else about the draws is kept. Optional: a state without it (it drew nothing, or an earlier engine parked it) takes the host's seed.

- **Version 4, unchanged (0.17.1):** a `b0` step may enter a write's refusal handler (`write d { … } else (why) { … }`, bound or not), as a `b` step enters an `if` arm: `s0.b0.s1` is the handler's second statement, and `why` is an ordinary binding of the handler's scope. A resume there never sends the write again. No member is added; no earlier engine wrote a `b` step into a write, so no saved state changes meaning.
- **Version 4, unchanged:** `declared` on a held name's descriptor and `heldTypes` on the state, so a resume can check the run by the types its values had when it parked. Optional: a state without them is checked as before, and a name rebuilt from it carries none, so the next park writes no `heldTypes`.
- **Version 4, unchanged:** `recordedValueBytes`, the bytes of recorded step values the run had spent ([run-trace.md](run-trace.md)), so a resumed segment's value budget is the run's. Optional: a state without it spent none.
- **Version 4 (0.14, `lazy` retired).** `lazy` is retired for a closure, and the engine no longer keeps a walk to run at each read: a version 4 state holds no `lazyWalk` descriptor and no node edge of kind `deferred`. A version 3 reader would read version 4 exactly; the version moved because a version 3 state may hold a kept walk, which a 0.14 engine cannot run. It reads a version 3 state as version 4 when it holds none, and refuses one holding a kept walk by name, before anything is rehydrated.
- **Version 3 (0.13, waits on listenable edges).** An await on an adapter's edge parks on a wait its record opened when it entered the run, not on a key: a record's descriptor carries its `waits`, the state its trigger's (`eventWaits`), and an await's state the values its WHERE captured (`captured`), which a re-entry judges arrivals with. A version 2 reader would drop all three, and a version 2 state's awaits wait on keys no 0.13 host wakes, so the version moved and a version 2 state is refused by name, naming 0.12. A 0.12 run parked on a `sleep` is refused the same way: its pin is 0.12's, which a 0.13 release does not run either.
- **Version 2 (the Rust engine; shrink-park, 2026-10-16).** Code is named by its place in the pinned program rather than carried as its syntax tree (a member frame's op by its span), and the state pins the run's libraries (`libraries`, each its text or a `park.sources` hash). A version 1 reader would misread every closure, walk, body-local declaration and frame, so the version moved. The Rust engine writes and reads only version 2; the TypeScript engine, which runs the earlier integer-pinned languages, writes and reads only version 1, and refuses a version 2 state by name. No version 2 state predates it (this language was unreleased), so nothing waits to be read across the change.

- **Version 1.** The first version, the TypeScript engine's. Since it was first written it has gained, each optional with its absence meaning the earlier behaviour: `presenceBind` (a presence marker bound at wake), `until` (a recurring-clock timer park), `frames` (parks inside a called body, a collection op's member, or a run-time arm), and `suspended` with `journal` (engine-initiated suspensions that replay finished calls). Descriptors have gained `recordValue`, `nodeRef`, a node's `id`, the kept field orders, the `file` value descriptor and `fileFields` (PLAN-07A Task 4d: a file is said to be one, never recognised by its keys), a node's `landedOn` (the edge of a run-built node it landed on), and a handle's `old` / `oldIsSelf` (the record before its write, `-[:@old]->`) with its record's `foundData` and `snapshot` on the same terms. Only a run of the current language writes the last four, and both engines write and read them alike (`crates/movement-engine/src/park.rs`, since PLAN-07A Task 4c). Then (main's B7, B11, B13, mirrored by the Rust engine): a handle's `id` and the `handleRef` descriptor (one handle two places hold is written once, and a completed branch's export is written by one park, `#return` first), `file` on a `shape` or `movement` descriptor (the library it is declared in; absent, the root program, as a park written before it reads), and the `fileClosure` descriptor (a closure bound at a file's top level, by name, with its library's `file`). Each is optional and new: a park written before them holds none and resumes as it did.
