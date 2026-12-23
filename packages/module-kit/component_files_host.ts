// The host's side of `lf:module/call-files`: a component's files, moved as streams of bytes through
// the handle it is lent for one call, over the store the embedder passed. The limits, the texts and the
// order of the checks are those of `crates/module-component/src/files.rs`: a call's refusal first, then
// the caps on a name and a content type, each limit the declared size already passes, a place among
// the call's files and among its open streams, then a place in the budget of bytes in flight. A
// call lent nothing is answered why. When the call returns or passes its time limit the handle
// closes: every stream of it is closed, the bytes it held of the budget are given back once, and every
// file the store answered for a put that did not end whole is removed, as the tool's half written file
// is. A refusal reaches the module as its text. The store is the embedder's code: every answer of it is checked where it arrives.

import type { FileRef } from 'engine-contracts';
import { isPlainObject } from 'engine-contracts';

import type { ModuleLog } from './define';
import { CHUNK_BYTES, type FileLimits } from './file_limits';
import { vendorFileRefusal } from './retry_fetch';
import { isFileRef, ownerOf, sameJson, type FilesLending } from './files_lending';

export const CALL_FILES = 'lf:module/call-files';
export const CALL_FILES_VERSION = '0.1.0';

/** What one stream holds at most, and so reserves of the budget for its whole life: a chunk the module handed over and the one the store works on, or a chunk the module has not yet taken and the one the store reads next. */
export const STREAM_HOLDS = 2 * CHUNK_BYTES;
/** The longest file value `read` takes, and its deepest nesting: it is parsed before it is compared. */
export const FILE_VALUE_BYTES = 65_536;
export const FILE_VALUE_DEPTH = 32;
/** The most empty chunks a store may give in a row before the read yields the thread and asks again. */
const EMPTY_CHUNKS_PER_TURN = 64;

const ENDED = 'this call has ended';
const CLOSED = Symbol('the call closed');

/** What the store's own failure is told as; the module is trusted with the store's message. */
const storeFailed = (failure: unknown): string => `the file store failed: ${messageOf(failure)}`;

type CutKind = 'storeFailed' | 'fileLimit' | 'callLimit' | 'chunkTooLarge';

/** A read the host ended before the file's end: to the module its stream looks like the end of the file, so the call is kept from answering. */
export interface CutShort {
  /** The file's name when its value has one, else its value. */
  file: string;
  reason: string;
  kind: CutKind;
}

/** What was cut short, said for `who` (the module's quoted name where a host reports a call, as `CutShort::said_for` does; "the module" to the module itself). */
export function cutShortText(cut: CutShort, who = 'the module'): string {
  return `the file "${cut.file}" was cut short while ${who} read it: ${cut.reason}`;
}

const overTheFileLimit = (name: string, limits: FileLimits) => `the file "${name}" is over the limit of ${limits.fileBytes} bytes`;
const filesACall = (limits: FileLimits) => `this call stored ${limits.filesPerCall} files, the most one call may`;
const bytesACall = (limits: FileLimits) => `this call moved ${limits.bytesPerCall} bytes of files, the most one call may`;
const streamsACall = (limits: FileLimits) => `this call has ${limits.streamsPerCall} files open at once, the most one call may`;
const notReadable = (file: unknown) => `the file ${JSON.stringify(file)} is not in this call's arguments and was not stored by this call`;
const notAsDeclared = (name: string, declared: number, arrived: number | undefined) => `the file "${name}" was declared to be ${declared} bytes, but ${arrived ?? 'more'} arrived`;

/** Why a name or a content type is refused, if it is. The text does not repeat what it refuses. */
function refusedLabel(what: string, label: string, most: number): string | undefined {
  const bytes = Buffer.byteLength(label);
  if (bytes > most) return `a file's ${what} is at most ${most} bytes; this one is ${bytes}`;
  return /\p{Cc}/u.test(label) ? `a file's ${what} holds a control character` : undefined;
}

// ── The budget of bytes in flight ───────────────────────────────────────────

/** A count of bytes, handed out in the order they were asked for: a request that does not fit waits, and the ones behind it wait for it. */
class Allowance {
  #free: number;
  readonly #waiting: Array<{ bytes: number; grant: () => void }> = [];

  constructor(readonly most: number) {
    this.#free = most;
  }

  idle(): boolean {
    return this.#free === this.most && this.#waiting.length === 0;
  }

  held(): number {
    return this.most - this.#free;
  }

  /** Waits for `bytes`; refused as ended once `signal` aborts. A request over the most waits until then. */
  acquire(bytes: number, signal: AbortSignal): Promise<() => void> {
    return new Promise((resolve, reject) => {
      if (signal.aborted) return reject(ENDED);
      let given = false;
      const release = () => {
        if (given) return;
        given = true;
        this.#free += bytes;
        this.#serve();
      };
      const waiter = {
        bytes,
        grant: () => {
          signal.removeEventListener('abort', leave);
          resolve(release);
        },
      };
      const leave = () => {
        const at = this.#waiting.indexOf(waiter);
        if (at >= 0) this.#waiting.splice(at, 1);
        reject(ENDED);
        this.#serve();
      };
      signal.addEventListener('abort', leave, { once: true });
      this.#waiting.push(waiter);
      this.#serve();
    });
  }

  #serve(): void {
    for (let head = this.#waiting[0]; head !== undefined && head.bytes <= this.#free; head = this.#waiting[0]) {
      this.#free -= head.bytes;
      this.#waiting.shift();
      head.grant();
    }
  }
}

/** A budget of bytes in flight: each stream reserves `STREAM_HOLDS` of it for its whole life, and a tenant holds at most half of it. */
class InFlight {
  readonly #host: Allowance;
  readonly #tenants = new Map<string, Allowance>();

  constructor(private readonly most: number) {
    this.#host = new Allowance(most);
  }

  /** The tenant's share first, then the host's budget. A wait given up gives back what was held. */
  async reserve(tenant: string, signal: AbortSignal): Promise<() => void> {
    let share = this.#tenants.get(tenant);
    if (share === undefined) {
      // A tenant none of whose streams is open or waiting has nothing to remember.
      for (const [name, held] of this.#tenants) if (held.idle()) this.#tenants.delete(name);
      share = new Allowance(Math.floor(this.most / 2));
      this.#tenants.set(tenant, share);
    }
    const giveShare = await share.acquire(STREAM_HOLDS, signal);
    try {
      const giveHost = await this.#host.acquire(STREAM_HOLDS, signal);
      return () => {
        giveHost();
        giveShare();
      };
    } catch (ended) {
      giveShare();
      throw ended;
    }
  }

  held(): { host: number; tenants: Record<string, number> } {
    return { host: this.#host.held(), tenants: Object.fromEntries([...this.#tenants].map(([tenant, share]) => [tenant, share.held()])) };
  }
}

const budgets = new Map<number, InFlight>();

/** The one budget of the process for this many bytes: every call of every host that names the number reserves from it. */
function budgetOf(inFlightBytes: number): InFlight {
  const known = budgets.get(inFlightBytes);
  if (known !== undefined) return known;
  const made = new InFlight(inFlightBytes);
  budgets.set(inFlightBytes, made);
  return made;
}

/** What the process's budget for `inFlightBytes` holds now, in all and per tenant: what a host reads to see that every call gave back what it took. */
export function bytesInFlight(inFlightBytes: number): { host: number; tenants: Record<string, number> } {
  return budgetOf(inFlightBytes).held();
}

// ── One call's files ────────────────────────────────────────────────────────

/**
 * What one stream holds while it is open: its place among the call's open streams, its bytes of the
 * budget, and the stream itself. Taken once and given back once: every path that ends a stream (its
 * own end, a failure, the call's closing) releases it, and a second release does nothing.
 */
class Reservation {
  readonly #held: Array<() => void> = [];
  #released = false;

  constructor(private readonly onRelease: () => void) {}

  /** Adds `give` to what the release gives back; given back at once if the release came first. */
  hold(give: () => void): void {
    if (this.#released) give();
    else this.#held.push(give);
  }

  release(): void {
    if (this.#released) return;
    this.#released = true;
    // The stream ends before its place and its bytes are given back.
    for (const give of this.#held.splice(0).reverse()) give();
    this.onRelease();
  }
}

type Lent = Extract<FilesLending, { kind: 'lent' }>;

/** A file the store answered for one of the call's puts: removed when the call ends unless the put ended whole (`Part` in `crates/module-component/src/files.rs`). */
interface Answered {
  lent: Lent;
  file: FileRef;
  /** The file value as JSON, as the module was answered it. */
  value: unknown;
  /** The put ended whole and the module was answered the file. */
  whole: boolean;
}

/** What a value is, said in a refusal that names an answer of the wrong kind. */
function kindOf(value: unknown): string {
  if (value === null) return 'null';
  if (Array.isArray(value)) return 'a list';
  const type = typeof value;
  switch (type) {
    case 'undefined':
      return 'nothing';
    case 'string':
      return 'a string';
    case 'number':
      return 'a number';
    case 'bigint':
      return 'a big whole number';
    case 'boolean':
      return 'a boolean';
    case 'symbol':
      return 'a symbol';
    case 'function':
      return 'a function';
    case 'object':
      return 'an object';
    default:
      return type satisfies never;
  }
}

function messageOf(failure: unknown): string {
  return failure instanceof Error ? failure.message : String(failure);
}

/** `work`'s promise, with a throw before it returned one, or an answer that is not one, as a promise too. */
function attempt<T>(work: () => Promise<T>): Promise<T> {
  try {
    return Promise.resolve(work());
  } catch (failure) {
    return Promise.reject(failure);
  }
}

function chunkOf(value: unknown): Uint8Array {
  if (value instanceof Uint8Array) return value;
  if (Array.isArray(value) && value.every((member) => typeof member === 'number')) return Uint8Array.from(value);
  if (typeof value === 'number') return Uint8Array.of(value);
  throw new Error('a stream of bytes gave something that is not bytes');
}

function isAsyncIterator(value: unknown): value is AsyncIterator<unknown> {
  return typeof value === 'object' && value !== null && typeof Reflect.get(value, 'next') === 'function';
}

/** The iterator of `stream`, or why there is none: `stream` is said as `what`. */
function iteratorOf(stream: unknown, what = 'a file stream'): AsyncIterator<unknown> {
  const make: unknown = typeof stream === 'object' && stream !== null ? Reflect.get(stream, Symbol.asyncIterator) : undefined;
  if (typeof make !== 'function') throw new Error(`${what} is not an async iterable`);
  const iterator: unknown = Reflect.apply(make, stream, []);
  if (!isAsyncIterator(iterator)) throw new Error(`${what} made no iterator`);
  return iterator;
}

/** Ends a stream nobody will read, without waiting on it. */
function closeStream(iterator: AsyncIterator<unknown>): void {
  void attempt(async () => iterator.return?.()).catch(() => undefined);
}

/** The file value `file` as JSON, when it is short and shallow enough to parse. */
function fileValue(file: string): unknown {
  const bytes = Buffer.byteLength(file);
  if (bytes > FILE_VALUE_BYTES) throw `a file value is at most ${FILE_VALUE_BYTES} bytes; this one is ${bytes}`;
  if (nesting(file) > FILE_VALUE_DEPTH) throw `a file value nests at most ${FILE_VALUE_DEPTH} deep`;
  try {
    return JSON.parse(file);
  } catch (failure) {
    throw `a file value is JSON, and this one is not: ${messageOf(failure)}`;
  }
}

/** The deepest nesting of arrays and objects in `json`, outside its strings. */
function nesting(json: string): number {
  let depth = 0;
  let deepest = 0;
  let inString = false;
  let escaped = false;
  for (const char of json) {
    if (inString) {
      if (escaped) escaped = false;
      else if (char === '\\') escaped = true;
      else if (char === '"') inString = false;
    } else if (char === '"') inString = true;
    else if (char === '[' || char === '{') deepest = Math.max(deepest, (depth += 1));
    else if (char === ']' || char === '}') depth = Math.max(0, depth - 1);
  }
  return deepest;
}

function jsonText(value: unknown): string | undefined {
  try {
    return JSON.stringify(value);
  } catch {
    return undefined;
  }
}

/** The files part of one call's handle. */
export class CallFiles {
  #files = 0;
  #bytes = 0;
  #open = 0;
  /** The file values the call stored whole: the call may read them. */
  readonly #stored: unknown[] = [];
  readonly #answered: Answered[] = [];
  readonly #held = new Set<Reservation>();
  readonly #closing = new AbortController();
  #cut: CutShort | undefined;

  constructor(
    private readonly lending: FilesLending,
    private readonly log: Pick<ModuleLog, 'error'>,
  ) {}

  /** The first read the host cut short, said for `who`, the one that was reading. */
  cutShort(who: string): string | undefined {
    return this.#cut === undefined ? undefined : cutShortText(this.#cut, who);
  }

  /**
   * Closes every stream of the call and gives back what they held; a function waiting is answered
   * ended. A file the store answered for a put that did not end whole is removed; one put whole is
   * kept, as the tool keeps it, whatever the call then answers.
   */
  close(): void {
    if (this.#closing.signal.aborted) return;
    this.#closing.abort();
    for (const held of [...this.#held]) held.release();
    for (const put of this.#answered) if (!put.whole) this.#remove(put.lent, put.file);
  }

  #remove(lent: Lent, file: FileRef): void {
    attempt(() => lent.store.remove({ tenant: lent.tenant, file })).catch((failure: unknown) => {
      this.log.error(`the file "${file.name}" this call stored could not be removed: ${messageOf(failure)}`);
    });
  }

  #lent(): Lent {
    if (this.lending.kind === 'refused') throw this.lending.why;
    if (this.#closing.signal.aborted) throw ENDED;
    return this.lending;
  }

  /**
   * A place among the call's files and its open streams, then its bytes of the budget, as one
   * reservation the call's closing releases too; or why there is none. The file is counted once
   * the stream is admitted, whether or not the budget is then granted.
   */
  async #take(lent: Lent): Promise<Reservation> {
    const { limits } = lent;
    if (this.#files >= limits.filesPerCall) throw filesACall(limits);
    if (this.#open >= limits.streamsPerCall) throw streamsACall(limits);
    this.#files += 1;
    this.#open += 1;
    const taken = new Reservation(() => this.#held.delete(taken));
    taken.hold(() => void (this.#open -= 1));
    this.#held.add(taken);
    try {
      taken.hold(await budgetOf(limits.inFlightBytes).reserve(lent.tenant, this.#closing.signal));
    } catch (ended) {
      taken.release();
      throw ended;
    }
    // Granted in the turn the call closed: the store is not asked.
    if (this.#closing.signal.aborted) {
      taken.release();
      throw ENDED;
    }
    return taken;
  }

  /** Counts `n` bytes against the call's bytes. */
  #countBytes(n: number, limits: FileLimits): void {
    if (this.#bytes + n > limits.bytesPerCall) throw bytesACall(limits);
    this.#bytes += n;
  }

  /** Stores the module's `body` through the store and answers the stored file's value as JSON. */
  async put(asked: { name: string; contentType: string; size: bigint | undefined; body: unknown }): Promise<string> {
    const { name, contentType, body } = asked;
    const moduleStream = iteratorOf(body);
    let lent: Lent;
    let size: number | undefined;
    let taken: Reservation;
    try {
      lent = this.#lent();
      const { limits } = lent;
      const refused = refusedLabel('name', name, limits.nameBytes) ?? refusedLabel('content type', contentType, limits.contentTypeBytes);
      if (refused !== undefined) throw refused;
      if (asked.size !== undefined) {
        if (asked.size > BigInt(limits.fileBytes)) throw overTheFileLimit(name, limits);
        size = Number(asked.size);
        if (this.#bytes + size > limits.bytesPerCall) throw bytesACall(limits);
      }
      taken = await this.#take(lent);
    } catch (refusal) {
      closeStream(moduleStream);
      throw refusal;
    }
    try {
      const handoff = new Handoff({ stream: moduleStream, name, declared: size, limits: lent.limits, count: (n) => this.#countBytes(n, lent.limits), closing: this.#closing.signal });
      taken.hold(() => handoff.end());
      const input = { tenant: lent.tenant, name, contentType, ...(size !== undefined ? { size } : {}), body: handoff.body() };
      const storing = attempt(() => lent.store.store(input));
      const answered = await raceClosed(
        storing.then((file: unknown) => ({ file }), (failure: unknown) => ({ failure })),
        this.#closing.signal,
      );
      if (answered === CLOSED) {
        // The store may still finish: what it stores for a call that ended is no one's.
        void storing.then((file: unknown) => (isFileRef(file) ? this.#remove(lent, file) : undefined), () => undefined);
        throw ENDED;
      }
      // What the module's stream broke is said before what the store made of the break.
      if ('failure' in answered) throw handoff.refusal ?? storeFailed(answered.failure);
      const { file } = answered;
      if (!isFileRef(file)) throw handoff.refusal ?? storeFailed(`store answered ${isPlainObject(file) ? 'an object that is not a file value' : kindOf(file)}, where a file value was expected`);
      const text = jsonText(file);
      if (text === undefined) throw handoff.refusal ?? storeFailed('store answered a file value that has no JSON form');
      const put: Answered = { lent, file, value: JSON.parse(text), whole: false };
      // The call may have closed between the store's answer and this turn: its closing removed the others.
      if (this.#closing.signal.aborted) {
        this.#remove(lent, file);
        throw ENDED;
      }
      this.#answered.push(put);
      if (handoff.refusal !== undefined) throw handoff.refusal;
      if (!(await handoff.settle())) throw handoff.refusal ?? `the file store stopped reading "${name}" before its end`;
      if (this.#closing.signal.aborted) throw ENDED;
      put.whole = true;
      this.#stored.push(put.value);
      return text;
    } finally {
      taken.release();
    }
  }

  /** Opens `file`, a file value as JSON, for the module to read. */
  async read(file: string): Promise<AsyncIterable<Uint8Array>> {
    const lent = this.#lent();
    const value = fileValue(file);
    if (!lent.readable.some((readable) => sameJson(readable, value)) && !this.#stored.some((kept) => sameJson(kept, value))) throw notReadable(value);
    const taken = await this.#take(lent);
    try {
      const opening = this.#openFile(lent, value);
      const opened = await raceClosed(opening, this.#closing.signal);
      if (opened === CLOSED) {
        // A stream the store opens for a call that ended is no one's to read.
        void opening.then(closeStream, () => undefined);
        throw ENDED;
      }
      const name = isFileRef(value) && typeof value.name === 'string' ? value.name : JSON.stringify(value);
      const reading = new Reading({ chunks: opened, file: name, limits: lent.limits, count: (n) => this.#countBytes(n, lent.limits), cut: (cut) => void (this.#cut ??= cut), closing: this.#closing.signal });
      taken.hold(() => reading.end());
      reading.onEnd(() => taken.release());
      return reading;
    } catch (failure) {
      taken.release();
      throw failure;
    }
  }

  /** The store's stream of `value`'s bytes, checked to be one. */
  async #openFile(lent: Lent, value: unknown): Promise<AsyncIterator<unknown>> {
    const owner = ownerOf(value);
    if (owner === undefined || !isFileRef(value)) throw 'this value names no file this host stores';
    if (owner.kind === 'adapter') throw vendorFileRefusal(owner.adapterType);
    const file: FileRef = { ...value, source: { store: 'document', objectUri: owner.objectUri } };
    let opened: unknown;
    try {
      opened = await attempt(() => lent.store.read({ tenant: lent.tenant, file }));
    } catch (failure) {
      throw storeFailed(failure);
    }
    try {
      return iteratorOf(opened, 'what read answered');
    } catch {
      throw storeFailed(`read answered ${kindOf(opened)}, where an async iterable of bytes was expected`);
    }
  }
}

/** The module's stream of a `put`, handed to the store one chunk at a time, each counted before the store sees it. */
class Handoff {
  /** Why the module's stream was refused, once it is. */
  refusal: string | undefined;
  /** The module's stream ended whole and as declared. */
  whole = false;
  #arrived = 0;
  #ended = false;
  /** The generator the store reads has finished or been stopped. */
  #over = false;
  #reading: AsyncGenerator<Uint8Array> | undefined;

  constructor(private readonly input: { stream: AsyncIterator<unknown>; name: string; declared: number | undefined; limits: FileLimits; count: (n: number) => void; closing: AbortSignal }) {}

  /** The call's handle closed: the store is told the call ended on its next read. */
  end(): void {
    this.#ended = true;
    closeStream(this.input.stream);
  }

  #refuse(why: string): Error {
    this.refusal ??= why;
    closeStream(this.input.stream);
    return new Error(why);
  }

  body(): AsyncGenerator<Uint8Array> {
    this.#reading = this.#chunks();
    return this.#reading;
  }

  /** After the store answered: whether the module's stream ended whole and as declared. A store that stops reading at the last chunk is let finish, and the end is read here. */
  async settle(): Promise<boolean> {
    if (this.whole) return true;
    if (this.#over || this.#reading === undefined) return false;
    try {
      return (await this.#reading.next()).done === true && this.whole;
    } catch {
      return false;
    }
  }

  async *#chunks(): AsyncGenerator<Uint8Array> {
    try {
      yield* this.#pulled();
    } finally {
      this.#over = true;
    }
  }

  async *#pulled(): AsyncGenerator<Uint8Array> {
    const { stream, name, declared, limits, count, closing } = this.input;
    for (;;) {
      if (this.#ended || closing.aborted) throw new Error(ENDED);
      const next = await raceClosed(stream.next(), closing);
      if (next === CLOSED || this.#ended) throw new Error(ENDED);
      if (next.done === true) break;
      let bytes: Uint8Array;
      try {
        bytes = chunkOf(next.value);
      } catch (failure) {
        throw this.#refuse(messageOf(failure));
      }
      for (let at = 0; at < bytes.length; at += CHUNK_BYTES) {
        const piece = bytes.subarray(at, at + CHUNK_BYTES);
        const arrived = this.#arrived + piece.length;
        try {
          if (arrived > limits.fileBytes) throw overTheFileLimit(name, limits);
          if (declared !== undefined && arrived > declared) throw notAsDeclared(name, declared, undefined);
          count(piece.length);
        } catch (refused) {
          throw this.#refuse(typeof refused === 'string' ? refused : String(refused));
        }
        this.#arrived = arrived;
        yield piece;
      }
    }
    // The module dropped its end: the file is whole, if it is the size declared.
    if (declared !== undefined && declared !== this.#arrived) throw this.#refuse(notAsDeclared(name, declared, this.#arrived));
    this.whole = true;
  }
}

/** `work`, or the call's end, whichever comes first; a failure of `work` that came second is no one's to handle. */
async function raceClosed<T>(work: Promise<T>, signal: AbortSignal): Promise<T | typeof CLOSED> {
  work.catch(() => undefined);
  if (signal.aborted) return CLOSED;
  let leave: (() => void) | undefined;
  const closed = new Promise<typeof CLOSED>((resolve) => {
    leave = () => resolve(CLOSED);
    signal.addEventListener('abort', leave, { once: true });
  });
  try {
    return await Promise.race([work, closed]);
  } finally {
    if (leave !== undefined) signal.removeEventListener('abort', leave);
  }
}

/** The host's end of a module's `read` stream: what the store gives, counted, ended at a limit the way a file ends. */
class Reading implements AsyncIterable<Uint8Array>, AsyncIterator<Uint8Array> {
  readonly #iterator: AsyncIterator<unknown>;
  #done = false;
  #onEnd: (() => void) | undefined;
  #sent = 0;

  constructor(private readonly input: { chunks: AsyncIterator<unknown>; file: string; limits: FileLimits; count: (n: number) => void; cut: (cut: CutShort) => void; closing: AbortSignal }) {
    this.#iterator = input.chunks;
  }

  [Symbol.asyncIterator](): AsyncIterator<Uint8Array> {
    return this;
  }

  onEnd(then: () => void): void {
    this.#onEnd = then;
  }

  /** Ended by the call, or the module dropping its end. */
  end(): void {
    if (this.#done) return;
    this.#done = true;
    closeStream(this.#iterator);
  }

  #finish(): IteratorResult<Uint8Array> {
    const then = this.#onEnd;
    this.#onEnd = undefined;
    this.end();
    then?.();
    return { done: true, value: undefined };
  }

  #cut(kind: CutKind, reason: string): IteratorResult<Uint8Array> {
    // Recorded before the module's stream ends, so before its call can answer.
    this.input.cut({ file: this.input.file, reason, kind });
    return this.#finish();
  }

  async next(): Promise<IteratorResult<Uint8Array>> {
    const { limits, count, closing } = this.input;
    for (let empty = 0; !this.#done; ) {
      let step: IteratorResult<unknown> | typeof CLOSED;
      try {
        step = await raceClosed(attempt(async () => this.#iterator.next()), closing);
      } catch (failure) {
        return this.#cut('storeFailed', messageOf(failure));
      }
      if (step === CLOSED || step.done === true) return this.#finish();
      const chunk = step.value;
      if (!(chunk instanceof Uint8Array)) return this.#cut('storeFailed', storeFailed(`read gave a chunk that is ${kindOf(chunk)}, where bytes were expected`));
      if (chunk.length === 0) {
        // A store that gives empty chunks for ever is ended by the call's time limit, not spun on.
        if ((empty += 1) % EMPTY_CHUNKS_PER_TURN === 0) await new Promise((turn) => setImmediate(turn));
        continue;
      }
      if (chunk.length > CHUNK_BYTES) return this.#cut('chunkTooLarge', `the store gave a chunk of ${chunk.length} bytes, over the ${CHUNK_BYTES} a chunk may hold`);
      if (this.#sent + chunk.length > limits.fileBytes) return this.#cut('fileLimit', `the file is over the limit of ${limits.fileBytes} bytes`);
      try {
        count(chunk.length);
      } catch (refused) {
        return this.#cut('callLimit', typeof refused === 'string' ? refused : String(refused));
      }
      this.#sent += chunk.length;
      return { done: false, value: chunk };
    }
    return { done: true, value: undefined };
  }

  /** The module dropped its end: the file is closed and its budget given back. */
  async return(): Promise<IteratorResult<Uint8Array>> {
    return this.#finish();
  }
}

// ── The handle's files, and the import ──────────────────────────────────────

const sessions = new WeakMap<object, CallFiles>();

/** Lends the call whose handle is `handle` the files `lending` allows. */
export function lendFiles(handle: object, lending: FilesLending, log: Pick<ModuleLog, 'error'>): CallFiles {
  const session = new CallFiles(lending, log);
  sessions.set(handle, session);
  return session;
}

function sessionOf(handle: unknown): CallFiles {
  const session = typeof handle === 'object' && handle !== null ? sessions.get(handle) : undefined;
  if (session === undefined) throw ENDED;
  return session;
}

/** A refusal is thrown as its text, as the state handle's are. */
async function answered<R>(call: () => Promise<R>): Promise<R> {
  try {
    return await call();
  } catch (failure) {
    throw typeof failure === 'string' ? failure : messageOf(failure);
  }
}

/** jco's import `lf:module/call-files`. */
export const callFilesImports: Record<string, unknown> = {
  put: (handle: unknown, name: string, contentType: string, size: bigint | undefined, body: unknown) => answered(() => sessionOf(handle).put({ name, contentType, size, body })),
  read: (handle: unknown, file: string) => answered(() => sessionOf(handle).read(file)),
};

/** What is wrong with the versions of `lf:module/call-files` among `names`, if anything. */
export function callFilesVersionRefusal(names: readonly string[]): string | undefined {
  for (const name of names) {
    const [imported, version] = name.split('@');
    if (imported === CALL_FILES && version !== CALL_FILES_VERSION) {
      return `imports ${CALL_FILES} at version ${version ?? '(none)'}, and this host lends it at version ${CALL_FILES_VERSION} (the one module-kit's world imports): build it against the module-kit this host is from`;
    }
  }
  return undefined;
}
