// Loads a movement artifact (built by scripts/build-movement-wasm.sh) and
// calls its hand-written C ABI: UTF-8 bytes in, UTF-8 JSON bytes out, every
// buffer freed by the side that did not allocate it. There are three artifacts,
// and this one loader serves all:
//
//  - movement.wasm (crates/movement-engine, which links in crates/movement-
//    parser): the parser and the engine, built for run speed. Node
//    instantiates it synchronously when this module loads; the API runs
//    movements on it.
//  - movement.small.wasm: the same engine built for download size.
//    `useEngineBuild('small')` (Node) or `initEngine(bytes)` loads it.
//  - movement_parser.wasm (crates/movement-parser alone): the parser, the
//    lowering and the catalog. A browser loads it with `await initParser(url)`
//    (browsers refuse large synchronous compiles on the main thread), and so
//    never downloads the engine; the engine segments are then absent, and
//    refused by name.
//
// One compiled module serves two kinds of instance: the parser's, long-lived
// and replaced only after a trap, and one per engine segment
// (`openEngineSegment`), which lives exactly as long as its segment.
//
// Every instance imports `movement_env.call`: the environment services the
// engine asks JavaScript for mid-evaluation (env_services.ts).

// Declared here rather than taken from a lib: this package compiles without
// the DOM and Node libs, while lf-platform's apps/api and apps/web compile it with them.
// Module-scoped declarations shadow those globals instead of clashing.
declare const WebAssembly: {
  Module: new (bytes: Uint8Array) => WasmModule;
  Instance: new (module: WasmModule, imports: object) => { exports: Record<string, unknown> };
  compile(bytes: Uint8Array): Promise<WasmModule>;
};
declare const TextEncoder: new () => { encode(text: string): Uint8Array };
declare const TextDecoder: new (label: 'utf-8', options: { fatal: boolean }) => {
  decode(bytes: Uint8Array): string;
};
declare const fetch: (url: string) => Promise<{
  ok: boolean;
  status: number;
  arrayBuffer(): Promise<ArrayBuffer>;
}>;
declare const process: { versions?: { node?: string }; getBuiltinModule?(id: string): unknown } | undefined;
declare const window: unknown;
declare const __dirname: string;

import { answerEnvRequest } from './env_services';

interface WasmModule {
  readonly __wasmModule?: never;
}

type ParserFunction =
  | 'parse_program'
  | 'parse_program_eager'
  | 'parse_expression'
  | 'parse_nested_call'
  | 'spell_message'
  | 'plugin_name'
  | 'spell_code'
  | 'surface_table';

/** The lowering's exports take two inputs: the tree's JSON, and its source. */
type LoweringFunction = 'lower_expression' | 'lower_condition';

/** The catalog's export takes two inputs: the snapshot's JSON, and the query's. */
type CatalogFunction = 'catalog_query';

type WasmFunction = ParserFunction | LoweringFunction | CatalogFunction;

/** The Rust checker's exports, which only the engine's artifact carries. */
type CheckerFunction =
  | 'check_program'
  | 'check_answer'
  | 'check_cache_entry'
  | 'check_compatible'
  | 'standard_library'
  | 'language_version'
  | 'language_standing'
  | 'language_query'
  | 'describe_query'
  | 'story_analysis'
  | 'judge_arrival'
  | 'explain_arrival'
  | 'listen_identity'
  | 'landing_node'
  | 'landing_misfits'
  | 'waiting_fires';

interface ParserExports extends BufferExports {
  call(fn: WasmFunction, args: number[]): number;
  /** The Rust checker's exports: each absent from a module built without
   *  the engine (the browser's parser artifact, the loader test's). */
  checker: Partial<Record<CheckerFunction, (...args: number[]) => number>>;
}

interface Loaded {
  module: WasmModule;
  // Absent after a trap: the next call instantiates afresh from `module`.
  exports: ParserExports | undefined;
}

/**
 * The two builds of the engine artifact: the same engine, compiled for
 * run speed (`movement.wasm`, the default: a program runs about 1.4 times
 * faster) or for download size (`movement.small.wasm`: about 40% fewer
 * gzipped bytes).
 */
export type EngineBuild = 'speed' | 'small';

const ENGINE_FILES: Record<EngineBuild, string> = { speed: 'movement.wasm', small: 'movement.small.wasm' };
const OK = 0;
const ERROR = 1;

let loaded: Loaded | undefined;
// Which build `loaded` was read from disk as; absent when it came from bytes
// the caller passed.
let loadedBuild: EngineBuild | undefined;
let loadFailure: unknown;
let generation = 0;

/**
 * Thrown by a parse that runs before the parser has loaded: in a browser,
 * until `await initParser(…)` resolves; in Node, when the artifact could not
 * be read as this module loaded (the `cause`).
 */
export class MovementParserNotReady extends Error {
  constructor(loadFailure?: unknown) {
    super(
      loadFailure === undefined
        ? 'the movement parser is not ready: await initParser() before parsing'
        : `the movement parser did not load: ${loadFailure instanceof Error ? loadFailure.message : String(loadFailure)}`,
      loadFailure === undefined ? undefined : { cause: loadFailure },
    );
    this.name = 'MovementParserNotReady';
  }
}

const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true });

export async function initParser(bytesOrUrl?: Uint8Array | string): Promise<void> {
  if (bytesOrUrl === undefined) {
    if (loaded) return;
    if (!isNode()) {
      throw new Error(`initParser() needs the parser's .wasm bytes or URL outside Node (${ENGINE_FILES.speed})`);
    }
    loadFromDisk();
    return;
  }
  const bytes = typeof bytesOrUrl === 'string' ? await fetchBytes(bytesOrUrl) : bytesOrUrl;
  install(await WebAssembly.compile(bytes));
}

export function isParserReady(): boolean {
  return loaded !== undefined;
}

/** For a Node process's boot: throws `MovementParserNotReady`, saying why
 *  the load failed, unless the parser loaded with this module. */
export function assertParserReady(): void {
  if (!loaded) throw new MovementParserNotReady(loadFailure);
}

/**
 * Calls one parse export with `input` as its (pointer, length) pair, then
 * `extra` as its remaining scalar arguments, and returns the parsed JSON it
 * emits: the tree, or `{error: …}`.
 *
 * @internal Used by the parser wrappers; not part of the package surface.
 */
export function callJson(fn: ParserFunction, input: string | Uint8Array, extra: number[]): unknown {
  return call(fn, input, extra).json;
}

/**
 * `callJson` with the status the export returned: whether the JSON is the
 * tree or `{error: …}`, without guessing from its shape.
 *
 * @internal Used by the parser wrappers (parser/rust_parser.ts).
 */
export function callParser(
  fn: ParserFunction,
  input: string | Uint8Array,
  extra: number[],
): { ok: boolean; json: unknown } {
  return call(fn, input, extra);
}

/**
 * Calls one lowering export with the tree (as JSON) and the source text it
 * was parsed from, and returns the JSON it emits: the lowered value, or
 * `{error: …}`.
 *
 * @internal Used by the lowering wrapper (parser/expression/lower.ts).
 */
export function callLowering(fn: LoweringFunction, treeJson: string, source: string): { ok: boolean; json: unknown } {
  return call(fn, [treeJson, source], []);
}

/**
 * One catalog lookup or helper call (crates/movement-parser/src/catalog):
 * the snapshot and the query as JSON, and the JSON answer — `{value}`, `{}`
 * for an `undefined` answer, or `{error}`.
 *
 * @internal Used by the catalog differential; the checker's own callers
 * arrive with the Rust checker.
 */
export function callCatalog(snapshotJson: string, queryJson: string): { ok: boolean; json: unknown } {
  return call('catalog_query', [snapshotJson, queryJson], []);
}

/** What a check is asked with besides the source and snapshot
 *  (crates/movement-checker/src/abi.rs `AskedOptions`). The artifact checks
 *  in its own release's language and takes no pin. */
export interface CheckCallOptions {
  /** The release a move up starts from. */
  upgradingFrom?: string;
  /** The catalog key of the pure plugin the host limits a listen's senders
   *  with: an open listen told so on an upgrade is offered its check. */
  limitingFunction?: string;
  /** A check answer lists each top level function with what it may do. */
  functions?: true;
}

function optionsJson(options: CheckCallOptions): string {
  return JSON.stringify({
    upgradingFrom: options.upgradingFrom ?? null,
    limitingFunction: options.limitingFunction ?? null,
    ...(options.functions === true ? { functions: true } : {}),
  });
}

/**
 * The Rust checker over `source` (crates/movement-checker/src/abi.rs
 * `check_program`), on the parser's instance: the snapshot as JSON, the
 * options, and the reply — `{diagnostics}`, or `{error}` for a source that
 * does not parse or a snapshot that does not load.
 *
 * @internal Used by the Rust checker's wrapper (checker/rust_checker.ts).
 */
export function callCheckProgram(source: string, snapshotJson: string, options: CheckCallOptions): { ok: boolean; json: unknown } {
  return callChecker('check_program', [source, snapshotJson, optionsJson(options)], []);
}

/**
 * The Rust checker's answer to the engine's `check.program` request
 * (crates/movement-checker/src/answer.rs): `callCheckProgram`'s inputs, and
 * the reply — `{diagnostics, stamps, link?}`, or `{error}` for a source that
 * does not parse or a snapshot that does not load.
 *
 * @internal Used by the Rust checker's wrapper (checker/rust_checker.ts).
 */
export function callCheckAnswer(source: string, snapshotJson: string, options: CheckCallOptions): { ok: boolean; json: unknown } {
  return callChecker('check_answer', [source, snapshotJson, optionsJson(options)], []);
}

/**
 * The Rust checker's answer to the engine's `check.compatible` request
 * (crates/movement-checker/src/compatible.rs): the request as JSON, and the
 * reply — `{fits}`, `{undescribed: true}`, or `{error}`.
 *
 * @internal Used by the Rust checker's wrapper (checker/rust_checker.ts).
 */
export function callCheckCompatible(requestJson: string): { ok: boolean; json: unknown } {
  return callChecker('check_compatible', [requestJson], []);
}

/**
 * The entry a run of the request's text would hand back for its host's check
 * cache (crates/movement-engine/src/run.rs `check_cache_entry`): the request
 * as JSON (`{source, languageVersion, catalog, snapshotModels?}`), and the
 * reply — `{freshCheck}`, `{refused: true}`, or `{error}`.
 *
 * @internal Used by the cache's wrapper (checker/rust_checker.ts).
 */
export function callCheckCacheEntry(requestJson: string): { ok: boolean; json: unknown } {
  return callChecker('check_cache_entry', [requestJson], []);
}

/**
 * The Rust checker's built-in table (crates/movement-checker/src/types/
 * stdlib.rs `standard_library_json`): no input, and the reply — the table as
 * a JSON array.
 *
 * @internal Used by the table's wrapper (checker/standard_library.ts).
 */
export function callStandardLibrary(): { ok: boolean; json: unknown } {
  return callChecker('standard_library', [], []);
}

/**
 * The language the engine's artifact reads (crates/movement-engine/src/abi.rs
 * `language_version`): its release's version, as a JSON string.
 *
 * @internal Used by the Rust checker's wrapper (checker/rust_checker.ts).
 */
export function callLanguageVersion(): { ok: boolean; json: unknown } {
  return callChecker('language_version', [], []);
}

/**
 * How `pin` stands against the engine's artifact (crates/movement-engine/src/
 * abi.rs `language_standing`): `{standing, message}`.
 *
 * @internal Used by the Rust checker's wrapper (checker/rust_checker.ts).
 */
export function callLanguageStanding(pin: string): { ok: boolean; json: unknown } {
  return callChecker('language_standing', [pin], []);
}

/**
 * The language service (crates/movement-language/src/abi.rs
 * `language_query`): the source, the snapshot and the query as JSON, and the
 * reply — the native service's answer (an object, an array or `null`), or
 * `{error}` for a snapshot or a query that does not read.
 *
 * @internal Used by the service's wrapper (service/language_service.ts).
 */
export function callLanguageQuery(source: string, snapshotJson: string, queryJson: string): { ok: boolean; json: unknown } {
  return callChecker('language_query', [source, snapshotJson, queryJson], []);
}

/**
 * The describing query (crates/movement-language/src/describe.rs
 * `describe_query`): the snapshot and the request as JSON, and the reply —
 * what the snapshot holds, or the one connection or place an address names,
 * as the description value — or `{error}` for a snapshot or a request that
 * does not read.
 *
 * @internal Used by the description's wrapper (service/description.ts).
 */
export function callDescribeQuery(snapshotJson: string, requestJson: string): { ok: boolean; json: unknown } {
  return callChecker('describe_query', [snapshotJson, requestJson], []);
}

/**
 * The checker's story analysis (crates/movement-checker/src/story.rs
 * `story_analysis`): `callCheckProgram`'s inputs, and the reply —
 * `{storyAnalysisVersion, diagnostics, scopes, symbols, writes, nodes,
 * bodies, shapes}`, or `{error}` for a source that does not parse or a
 * snapshot that does not load.
 *
 * @internal Used by the analysis's wrapper (checker/story_analysis.ts).
 */
export function callStoryAnalysis(source: string, snapshotJson: string, options: CheckCallOptions): { ok: boolean; json: unknown } {
  return callChecker('story_analysis', [source, snapshotJson, optionsJson(options)], []);
}

/**
 * Whether an arrival fires a listen (crates/movement-engine/src/abi.rs
 * `judge_arrival`): `{plan, arrival, nowMs, answers?}` as JSON, and the reply
 * — the verdict, `{fires: true}`, `{skips}`, `{undecided}`, or `{asks}` for a
 * host function the answers do not answer yet — or `{error}` for an input
 * that does not read.
 *
 * @internal Used by the engine's judge (movement-engine triggers/listen_plans.ts).
 */
export function callJudgeArrival(inputJson: string): { ok: boolean; json: unknown } {
  return callChecker('judge_arrival', [inputJson], []);
}

/**
 * `callJudgeArrival`'s verdict with the term of the filter that skipped the
 * arrival (crates/movement-engine/src/abi.rs `explain_arrival`): the same
 * input, and the reply `{verdict, firstFailed?}`, or `{error}`.
 *
 * @internal Used by the engine's judge (movement-engine triggers/listen_plans.ts).
 */
export function callExplainArrival(inputJson: string): { ok: boolean; json: unknown } {
  return callChecker('explain_arrival', [inputJson], []);
}

/**
 * What makes a listen one listen (crates/movement-engine/src/abi.rs
 * `listen_identity`, `ListenPlan::identity`): the plan as JSON, and the reply
 * — `{identity}` — or `{error}` for a plan that does not read.
 *
 * @internal Used by the engine's pipeline names (movement-engine triggers/listen_plans.ts).
 */
export function callListenIdentity(planJson: string): { ok: boolean; json: unknown } {
  return callChecker('listen_identity', [planJson], []);
}

/**
 * The node a listen states its landing is, as a program declares it, as data
 * (crates/movement-engine/src/abi.rs `landing_node`): `{source, node,
 * types?}` as JSON (`types`, the check's `resolvedType` stamps of `source`),
 * and the reply — `{declared}` — or `{error}` for an input that does not
 * read, a source that does not parse, types that do not fit it, one that
 * declares no such node, or, handed no types, a field only the check types.
 *
 * @internal Used by the engine's landing check (movement-engine triggers/listen_plans.ts).
 */
export function callLandingNode(inputJson: string): { ok: boolean; json: unknown } {
  return callChecker('landing_node', [inputJson], []);
}

/**
 * What of an arrival's landing does not fit the node a listen states it is
 * (crates/movement-engine/src/abi.rs `landing_misfits`): `{source, node,
 * types?, landing}`, or `{declared, landing}` with what `landing_node` answered, as
 * JSON, and the reply — `{node, misfits}`, the misfits empty when it fits —
 * or `{error}` for an input that does not read, a source that does not
 * parse, or one that declares no such node.
 *
 * @internal Used by the engine's landing check (movement-engine triggers/listen_plans.ts).
 */
export function callLandingMisfits(inputJson: string): { ok: boolean; json: unknown } {
  return callChecker('landing_misfits', [inputJson], []);
}

/**
 * The `fire` statements each waiting run can still reach, held to the
 * project's current text (crates/movement-engine/src/abi.rs
 * `waiting_fires`): `{catalog, runs: [{id, source, movementName, libraries,
 * state, own}]}` as JSON, and the reply — `{findings, compared, unjudged,
 * skipped}` — or `{error}` for an input that does not read. Throws, naming
 * the export, when the artifact is older than the entry.
 *
 * @internal Used by a host that reports a deploy's effect on waiting runs.
 */
export function callWaitingFires(inputJson: string): { ok: boolean; json: unknown } {
  return callChecker('waiting_fires', [inputJson], []);
}

function callChecker(fn: CheckerFunction, inputs: string[], extra: number[]): { ok: boolean; json: unknown } {
  const exports = currentExports();
  const checker = exports.checker[fn];
  if (checker === undefined) throw new Error(`this movement artifact has no ${fn}()`);
  let reply: { status: number; text: string };
  try {
    reply = exchange(exports, inputs, (pairs, slots) => checker(...pairs, ...extra, slots, slots + 4));
  } catch (trap) {
    if (!(trap instanceof WasmTrap)) throw trap;
    if (loaded) loaded.exports = undefined;
    throw new Error(`movement checker crashed in ${fn}: ${trap.detail}`, { cause: trap.trapped });
  }
  return statusReply(reply, `movement checker returned unknown status %s from ${fn}`);
}

/** `inputs`: one (pointer, length) pair each, in order, before `extra`. */
function call(
  fn: WasmFunction,
  inputs: string | Uint8Array | Array<string | Uint8Array>,
  extra: number[],
): { ok: boolean; json: unknown } {
  const exports = currentExports();
  let reply: { status: number; text: string };
  try {
    reply = exchange(exports, Array.isArray(inputs) ? inputs : [inputs], (pairs, slots) =>
      exports.call(fn, [...pairs, ...extra, slots, slots + 4]),
    );
  } catch (trap) {
    if (!(trap instanceof WasmTrap)) throw trap;
    // A trap (a Rust panic aborts) leaves the instance's heap in an unknown
    // state, so it is never called again.
    if (loaded) loaded.exports = undefined;
    throw new Error(`movement parser crashed in ${fn}: ${trap.detail}`, { cause: trap.trapped });
  }
  return statusReply(reply, `movement parser returned unknown status %s from ${fn}`);
}

/** What every instance's exports share: memory, its allocator, and the
 *  panic message a trap leaves behind. */
interface BufferExports {
  memory: { readonly buffer: unknown };
  alloc(len: number): number;
  dealloc(ptr: number, len: number): void;
  lastPanic(outPtrPtr: number, outLenPtr: number): void;
}

/** What V8 throws through an instance when its own stack runs out. By its
 *  message, since the class is another realm's where a test runner's is (and
 *  an engine that words it otherwise, as Bun's does, reads as a crash). */
function isStackOverflow(error: unknown): boolean {
  return error instanceof Error && error.name === 'RangeError' && error.message === 'Maximum call stack size exceeded';
}

/**
 * An engine segment ended by V8's stack running out under it, which is not the
 * engine crashing: nothing in it went wrong but how deep the movement went. The
 * instance goes with it, as with a trap.
 */
export class EngineStackRanOut extends Error {
  constructor(readonly call: string) {
    super(`the movement engine ran out of stack in ${call}`);
    this.name = 'EngineStackRanOut';
  }
}

/** A call that trapped; `detail` is the trap and the panic message, if any. */
class WasmTrap extends Error {
  constructor(
    readonly trapped: unknown,
    readonly detail: string,
  ) {
    super(detail);
  }
}

/**
 * Copies each input into the instance, calls `invoke` with their (pointer,
 * length) pairs flattened and an 8-byte pair of out slots, and reads back the
 * UTF-8 output the call wrote there, freeing everything it allocated. A trap
 * is rethrown as a `WasmTrap` carrying the panic message, read from the
 * trapped instance's memory, the one place it lives.
 */
function exchange(
  exports: BufferExports,
  inputs: Array<string | Uint8Array>,
  invoke: (pairs: number[], slots: number) => number,
): { status: number; text: string } {
  const buffers = inputs.map(input => (typeof input === 'string' ? encoder.encode(input) : input));
  let slots: number | undefined;
  try {
    const pairs = buffers.map(bytes => {
      const ptr = exports.alloc(bytes.length);
      memoryBytes(exports).set(bytes, ptr);
      return { ptr, len: bytes.length };
    });
    slots = exports.alloc(8);
    const status = invoke(
      pairs.flatMap(p => [p.ptr, p.len]),
      slots,
    );
    for (const p of pairs) exports.dealloc(p.ptr, p.len);
    const view = new DataView(memoryBuffer(exports));
    const outPtr = view.getUint32(slots, true);
    const outLen = view.getUint32(slots + 4, true);
    exports.dealloc(slots, 8);
    const text = decoder.decode(memoryBytes(exports).subarray(outPtr, outPtr + outLen));
    exports.dealloc(outPtr, outLen);
    return { status, text };
  } catch (cause) {
    const panic = slots === undefined ? undefined : panicMessage(exports, slots);
    throw new WasmTrap(cause, `${String(cause)}${panic ? `: ${panic}` : ''}`);
  }
}

/** `unknownStatus` names the call, with `%s` where the status goes. */
function statusReply(reply: { status: number; text: string }, unknownStatus: string): { ok: boolean; json: unknown } {
  if (reply.status !== OK && reply.status !== ERROR) {
    throw new Error(unknownStatus.replace('%s', String(reply.status)));
  }
  return { ok: reply.status === OK, json: JSON.parse(reply.text) };
}

/** What the Rust panic hook recorded before the trap, read through the
 *  out slots the failed call had already allocated. A static buffer, so it
 *  is not freed. Best effort: the error is thrown either way. */
function panicMessage(exports: BufferExports, slots: number): string | undefined {
  try {
    exports.lastPanic(slots, slots + 4);
    const view = new DataView(memoryBuffer(exports));
    const ptr = view.getUint32(slots, true);
    const len = view.getUint32(slots + 4, true);
    return len === 0 ? undefined : decoder.decode(memoryBytes(exports).subarray(ptr, ptr + len));
  } catch {
    return undefined;
  }
}

/**
 * One engine segment's conversation (crates/movement-engine/src/abi.rs):
 * `start` and `answer` each return the next step as `{ok: true, json}` —
 * `{pending: [{id, family, method, args}]}` or `{done: result}` — or a
 * protocol misuse as `{ok: false, json: {error: {message}}}`. A trap
 * (a panic) throws with the panic's message and ends the segment.
 */
export interface EngineSegment {
  start(inputJson: string): { ok: boolean; json: unknown };
  answer(id: number, answerJson: string): { ok: boolean; json: unknown };
  /** Drops the segment's state. The instance is never used again. */
  finish(): void;
}

/** Resolves once the engine can open segments: the parser's load, since
 *  they are one artifact. */
export async function initEngine(bytesOrUrl?: Uint8Array | string): Promise<void> {
  await initParser(bytesOrUrl);
}

/**
 * Makes the engine this process runs the named build, read from the
 * package's own folder in Node. A process loads the speed build when this
 * module loads, so only `'small'` has anything to do; both builds give the
 * same answers and the same traces. The choice is the process's: the parser
 * and every segment opened afterwards use it, while a segment already open
 * keeps the instance it has. Outside Node, pass the file's bytes or URL to
 * `initEngine` instead.
 */
export function useEngineBuild(build: EngineBuild): void {
  if (loaded && loadedBuild === build) return;
  if (!isNode()) {
    throw new Error(`useEngineBuild needs Node; outside it pass the bytes or URL of ${ENGINE_FILES[build]} to initEngine()`);
  }
  loadFromDisk(build);
}

/** A fresh instance for one segment: its memory is the segment's, and goes
 *  with it. */
export function openEngineSegment(): EngineSegment {
  if (!loaded) throw new MovementParserNotReady(loadFailure);
  const exports = readEngineExports(newInstance(loaded.module));
  let state: 'open' | 'trapped' | 'finished' = 'open';
  const step = (fn: string, inputJson: string, invoke: (pairs: number[], slots: number) => number) => {
    if (state !== 'open') throw new Error(`the engine segment is ${state}: ${fn} cannot be called`);
    try {
      return statusReply(exchange(exports, [inputJson], invoke), `movement engine returned unknown status %s from ${fn}`);
    } catch (trap) {
      if (!(trap instanceof WasmTrap)) throw trap;
      state = 'trapped';
      if (isStackOverflow(trap.trapped)) throw new EngineStackRanOut(fn);
      throw new Error(`movement engine crashed in ${fn}: ${trap.detail}`, { cause: trap.trapped });
    }
  };
  return {
    start: inputJson => step('engine_start', inputJson, (pairs, slots) => exports.start(...pairs, slots, slots + 4)),
    answer: (id, answerJson) =>
      step('engine_answer', answerJson, (pairs, slots) => exports.answer(id, ...pairs, slots, slots + 4)),
    finish: () => {
      const open = state === 'open';
      state = 'finished';
      if (!open) return;
      try {
        exports.finish();
      } catch (error) {
        // Letting go of calls open as deep as the stack held. The instance is
        // never used again, so what it did not get to goes with its memory.
        if (!isStackOverflow(error)) throw error;
      }
    },
  };
}

interface EngineExports extends BufferExports {
  start(...args: number[]): number;
  answer(...args: number[]): number;
  finish(): void;
}

/**
 * How many instances have been created. Each trap discards one.
 *
 * @internal Test seam for the re-instantiation path.
 */
export function parserGeneration(): number {
  return generation;
}

function currentExports(): ParserExports {
  if (!loaded) {
    throw new MovementParserNotReady(loadFailure);
  }
  loaded.exports ??= instantiate(loaded.module);
  return loaded.exports;
}

function install(module: WasmModule, build?: EngineBuild): void {
  const exports = instantiate(module);
  loaded = { module, exports };
  loadedBuild = build;
  loadFailure = undefined;
}

function instantiate(module: WasmModule): ParserExports {
  const exports = readExports(newInstance(module));
  generation += 1;
  return exports;
}

/**
 * A fresh instance of `module`, its `movement_env.call` import answering
 * from this runtime: the request's JSON in, the `{value}` reply copied into
 * a buffer of the instance's own `alloc` (the Rust side frees it), through
 * the two out slots. Status 1 with `{error: {message}}` for a request it
 * cannot read or answer. Only a failure to hand the reply back (the
 * instance's `alloc` trapping, or its memory gone) throws through the
 * instance, which then traps as any call into it would.
 */
function newInstance(module: WasmModule): Record<string, unknown> {
  let raw: Record<string, unknown> | undefined;
  let read: ReturnType<typeof exportReader> | undefined;
  const call = (requestPtr: number, requestLen: number, outPtrPtr: number, outLenPtr: number): number => {
    if (raw === undefined) throw new Error('the movement artifact called its environment while instantiating');
    read ??= exportReader(raw, 'movement engine');
    const exports = read;
    let status = OK;
    let bytes: Uint8Array;
    try {
      const request: unknown = JSON.parse(decoder.decode(memoryBytes(exports).slice(requestPtr, requestPtr + requestLen)));
      bytes = encoder.encode(JSON.stringify(answerEnvRequest(request)));
    } catch (error) {
      // Whatever the host's answer throws, its own stack overflow included
      // (a service recursing on a deep value), is a failed answer. From in
      // here the host's recursion cannot be told from the engine's frames
      // having filled V8's stack; the engine's running out surfaces from its
      // call, at the next frame that needs stack.
      status = ERROR;
      bytes = encoder.encode(JSON.stringify({ error: { message: error instanceof Error ? error.message : String(error) } }));
    }
    const ptr = exports.buffers.alloc(bytes.length);
    memoryBytes(exports).set(bytes, ptr);
    const view = new DataView(memoryBuffer(exports));
    view.setUint32(outPtrPtr, ptr, true);
    view.setUint32(outLenPtr, bytes.length, true);
    return status;
  };
  raw = new WebAssembly.Instance(module, { movement_env: { call } }).exports;
  return raw;
}

function readExports(raw: Record<string, unknown>): ParserExports {
  const { memory, exported, number, buffers } = exportReader(raw, 'movement parser');
  const parsers: Record<WasmFunction, (...args: number[]) => unknown> = {
    parse_program: exported('parse_program'),
    parse_program_eager: exported('parse_program_eager'),
    parse_expression: exported('parse_expression'),
    parse_nested_call: exported('parse_nested_call'),
    spell_message: exported('spell_message'),
    plugin_name: exported('plugin_name'),
    spell_code: exported('spell_code'),
    surface_table: exported('surface_table'),
    lower_expression: exported('lower_expression'),
    lower_condition: exported('lower_condition'),
    catalog_query: exported('catalog_query'),
  };
  const checker: ParserExports['checker'] = {};
  for (const fn of [
    'check_program',
    'check_answer',
    'check_cache_entry',
    'check_compatible',
    'standard_library',
    'language_version',
    'language_standing',
    'language_query',
    'describe_query',
    'story_analysis',
    'judge_arrival',
    'explain_arrival',
    'listen_identity',
    'landing_node',
    'landing_misfits',
    'waiting_fires',
  ] as const) {
    if (typeof raw[fn] !== 'function') continue;
    const call = exported(fn);
    checker[fn] = (...args) => number(call(...args), fn);
  }
  return {
    memory,
    ...buffers,
    call: (fn, args) => number(parsers[fn](...args), fn),
    checker,
  };
}

// Read only when a segment opens, so a module without the engine (the
// loader test's hand-built one) still serves the parser.
function readEngineExports(raw: Record<string, unknown>): EngineExports {
  const { exported, number, buffers, memory } = exportReader(raw, 'movement engine');
  const start = exported('engine_start');
  const answer = exported('engine_answer');
  const finish = exported('engine_finish');
  return {
    memory,
    ...buffers,
    start: (...args) => number(start(...args), 'engine_start'),
    answer: (...args) => number(answer(...args), 'engine_answer'),
    finish: () => void finish(),
  };
}

function exportReader(raw: Record<string, unknown>, what: string) {
  const memory = raw.memory;
  if (typeof memory !== 'object' || memory === null || !('buffer' in memory)) {
    throw new Error(`${what} module exports no memory`);
  }
  const exported = (name: string): ((...args: number[]) => unknown) => {
    const fn = raw[name];
    if (typeof fn !== 'function') throw new Error(`${what} module exports no ${name}()`);
    return (...args) => fn(...args);
  };
  const number = (value: unknown, name: string): number => {
    if (typeof value !== 'number') throw new Error(`${what} ${name}() returned ${typeof value}`);
    return value;
  };
  const alloc = exported('alloc');
  const dealloc = exported('dealloc');
  const lastPanic = exported('last_panic');
  const buffers = {
    alloc: (len: number) => number(alloc(len), 'alloc'),
    dealloc: (ptr: number, len: number) => void dealloc(ptr, len),
    lastPanic: (outPtrPtr: number, outLenPtr: number) => void lastPanic(outPtrPtr, outLenPtr),
  };
  return { memory, exported, number, buffers };
}

// Read afresh on every access: growing the memory detaches the old buffer.
function memoryBuffer(exports: Pick<BufferExports, 'memory'>): ArrayBuffer {
  const buffer = exports.memory.buffer;
  if (!isArrayBuffer(buffer)) throw new Error('movement parser memory has no ArrayBuffer');
  return buffer;
}

function isArrayBuffer(value: unknown): value is ArrayBuffer {
  // A tag check rather than instanceof: under jest the buffer comes from
  // another realm.
  return Object.prototype.toString.call(value) === '[object ArrayBuffer]';
}

function memoryBytes(exports: Pick<BufferExports, 'memory'>): Uint8Array {
  return new Uint8Array(memoryBuffer(exports));
}

async function fetchBytes(url: string): Promise<Uint8Array> {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`could not fetch the movement parser from ${url}: HTTP ${response.status}`);
  return new Uint8Array(await response.arrayBuffer());
}

// The window check too: a bundler's browser `process` shim may carry
// `versions`, and a browser must never take the disk path.
function isNode(): boolean {
  return typeof window === 'undefined' && typeof process !== 'undefined' && typeof process.versions?.node === 'string';
}

function loadFromDisk(build: EngineBuild = 'speed'): void {
  const file = ENGINE_FILES[build];
  // getBuiltinModule rather than require('fs'): bundlers resolve a literal
  // require for the browser and fail on `fs`.
  const fs = process?.getBuiltinModule?.('fs');
  if (typeof fs !== 'object' || fs === null || !('readFileSync' in fs) || typeof fs.readFileSync !== 'function') {
    throw new Error('this Node has no process.getBuiltinModule("fs") (needs Node 22.3+)');
  }
  const bytes: unknown = fs.readFileSync(`${__dirname}/${file}`);
  if (!ArrayBuffer.isView(bytes)) throw new Error(`reading ${file} did not return bytes`);
  install(new WebAssembly.Module(new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)), build);
}

if (isNode()) {
  // Recorded rather than thrown so a bundle that cannot reach the file (a
  // server bundle with a rewritten __dirname) still loads; the first parse
  // then throws with this as its cause.
  try {
    loadFromDisk();
  } catch (failure) {
    loadFailure = failure;
  }
}
