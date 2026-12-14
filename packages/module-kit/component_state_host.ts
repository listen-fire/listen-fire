// The host's side of `lf:module/call-scope`: the handle a module is lent for
// one call, through which it reaches the module state the call was lent. The
// bounds and the texts are those of `crates/module-component/src/state.rs`; the
// order in each method is too: sizes, ended, the lending's refusal and the
// count, a turn among the call's, a turn among the process's, ended, the store.

import type { ModuleLog } from './define';
import { CALL_ENDED, CURSOR_BYTES, KEY_BYTES, StateRefusal, utf8Bytes, VALUE_BYTES, whileCallLasts } from './module_state';
import type { StatePage, StateSwap } from './module_state';
import type { Lending, StatePlace } from './state_lending';

/** `set`, `delete` and `compareAndSet`, counted whether or not they wrote. */
export const WRITES_PER_CALL = 1000;
/** `get` and `entries`. */
export const READS_PER_CALL = 10_000;
export const IN_FLIGHT_PER_CALL = 16;
/** Each waiting call holds its arguments, so the next is refused rather than kept. */
export const WAITING_PER_CALL = 256;
export const STORE_CALLS_AT_ONCE = 4;

export const CALL_SCOPE = 'lf:module/call-scope';
export const CALL_SCOPE_VERSION = '0.1.0';

const ENDED = CALL_ENDED;
/** What a module is told when the store fails; the store's own error goes to the host's log. */
export const STORE_FAILED = 'the module state store failed';

/** Fixed turns, handed on in the order they were asked for. A waiter can be
 *  cancelled until its turn is handed over; one handed over is the waiter's to give back. */
class Turns {
  #free: number;
  readonly #queue: Array<{ go: () => void; fail: (reason: string) => void }> = [];

  constructor(count: number) {
    this.#free = count;
  }

  tryTake(): boolean {
    if (this.#free === 0) return false;
    this.#free -= 1;
    return true;
  }

  wait(): Waiter {
    let queued: { go: () => void; fail: (reason: string) => void } | undefined;
    const promise = new Promise<void>((resolve, reject) => {
      queued = { go: resolve, fail: reject };
    });
    if (queued === undefined) throw new Error('a promise runs its executor at once');
    const waiting = queued;
    this.#queue.push(waiting);
    return {
      turn: promise,
      cancel: (reason) => {
        const at = this.#queue.indexOf(waiting);
        if (at < 0) return;
        this.#queue.splice(at, 1);
        waiting.fail(reason);
      },
    };
  }

  give(): void {
    const next = this.#queue.shift();
    if (next === undefined) this.#free += 1;
    else next.go();
  }
}

interface Waiter {
  turn: Promise<void>;
  cancel(reason: string): void;
}

/** The whole process shares these: no number of calls or modules reaches the store more than this at once. */
const processTurns = new Turns(STORE_CALLS_AT_ONCE);

type Use = 'read' | 'write';

/** One call's handle, while the call runs. */
class CallEntry {
  ended = false;
  #reads = 0;
  #writes = 0;
  #waiting = 0;
  readonly #turns = new Turns(IN_FLIGHT_PER_CALL);
  readonly #waiters = new Set<Waiter>();

  constructor(
    private readonly lending: Lending,
    private readonly log: Pick<ModuleLog, 'error'>,
    private readonly deadlineAt: number | undefined,
  ) {}

  /** The call has ended, or its time limit has passed: a module that never waits holds Node's thread past the limit, and no timer can close the handle meanwhile. */
  #over(): boolean {
    return this.ended || (this.deadlineAt !== undefined && Date.now() >= this.deadlineAt);
  }

  close(): void {
    this.ended = true;
    for (const waiter of this.#waiters) waiter.cancel(ENDED);
  }

  /** The place the call may use this way, or why it may not. */
  #place(using: Use): StatePlace {
    const { state } = this.lending;
    switch (state.kind) {
      case 'refused':
        throw state.why;
      case 'read':
        if (using === 'write') throw state.writesRefused;
        return this.#countRead(state.place);
      case 'readWrite':
        return using === 'read' ? this.#countRead(state.place) : this.#countWrite(state.place);
      default:
        return state satisfies never;
    }
  }

  #countRead(place: StatePlace): StatePlace {
    if (this.#reads >= READS_PER_CALL) throw `this call made ${READS_PER_CALL} reads of module state, the most one call may`;
    this.#reads += 1;
    return place;
  }

  #countWrite(place: StatePlace): StatePlace {
    if (this.#writes >= WRITES_PER_CALL) throw `this call made ${WRITES_PER_CALL} writes to module state, the most one call may`;
    this.#writes += 1;
    return place;
  }

  async #waitFor(turns: Turns): Promise<void> {
    const waiter = turns.wait();
    this.#waiters.add(waiter);
    try {
      await waiter.turn;
    } finally {
      this.#waiters.delete(waiter);
    }
  }

  /** A store's error can quote an address or a key, so the module is told only that the store failed; a refusal the kit's own wrapper made is told as it is. */
  async #fromStore<R>(work: (place: StatePlace) => Promise<R>, place: StatePlace): Promise<R> {
    try {
      return await work(place);
    } catch (failure) {
      if (failure instanceof StateRefusal) throw failure.message;
      this.log.error(`${STORE_FAILED}: ${failure instanceof Error ? failure.message : String(failure)}`);
      throw STORE_FAILED;
    }
  }

  /** `work` at the call's place, after a turn among the call's store calls and one among the process's; a call that ended meanwhile is refused. */
  async through<R>(using: Use, work: (place: StatePlace) => Promise<R>): Promise<R> {
    if (this.#over()) throw ENDED;
    const place = this.#place(using);
    if (!this.#turns.tryTake()) {
      if (this.#waiting >= WAITING_PER_CALL) throw `more than ${WAITING_PER_CALL} module state calls are waiting in this call`;
      this.#waiting += 1;
      try {
        await this.#waitFor(this.#turns);
      } finally {
        this.#waiting -= 1;
      }
    }
    try {
      if (this.#over()) throw ENDED;
      if (!processTurns.tryTake()) await this.#waitFor(processTurns);
      try {
        if (this.#over()) throw ENDED;
        return await whileCallLasts(() => this.#over(), () => this.#fromStore(work, place));
      } finally {
        processTurns.give();
      }
    } finally {
      this.#turns.give();
    }
  }
}

/** A refusal reaches the module as its text. */
async function answered<R>(call: () => Promise<R>): Promise<R> {
  try {
    return await call();
  } catch (failure) {
    throw typeof failure === 'string' ? failure : failure instanceof Error ? failure.message : String(failure);
  }
}

function checkKey(key: string): void {
  const n = utf8Bytes(key);
  if (n < 1 || n > KEY_BYTES) throw `a module state key is 1 to ${KEY_BYTES} bytes; this one is ${n}`;
}

function checkValueSize(key: string, value: string): void {
  const n = utf8Bytes(value);
  if (n > VALUE_BYTES) throw `the value of "${key}" is ${n} bytes; a module state value may be at most ${VALUE_BYTES} bytes`;
}

function checkPrefix(prefix: string): void {
  const n = utf8Bytes(prefix);
  if (n > KEY_BYTES) throw `a module state prefix is at most ${KEY_BYTES} bytes; this one is ${n}`;
}

function checkCursor(after: string | undefined): void {
  const n = after === undefined ? 0 : utf8Bytes(after);
  if (n > CURSOR_BYTES) throw `a module state cursor is at most ${CURSOR_BYTES} bytes; this one is ${n}`;
}

function checkExpected(key: string, expected: string | undefined): void {
  const n = expected === undefined ? 0 : utf8Bytes(expected);
  if (n > VALUE_BYTES) throw `the expected value of "${key}" is ${n} bytes; a module state value may be at most ${VALUE_BYTES} bytes`;
}

/** What jco's import `lf:module/call-scope` names `call-ctx`: the object a module is lent for one call. A refusal is thrown as its text. */
export class CallCtx {
  readonly #entry: CallEntry;

  constructor(entry: CallEntry) {
    this.#entry = entry;
  }

  async get(key: string): Promise<string | undefined> {
    return answered(async () => {
      checkKey(key);
      return this.#entry.through('read', ({ store, at }) => store.get(at, key));
    });
  }

  async set(key: string, value: string): Promise<void> {
    return answered(async () => {
      checkKey(key);
      checkValueSize(key, value);
      return this.#entry.through('write', ({ store, at }) => store.set(at, key, value));
    });
  }

  async delete(key: string): Promise<void> {
    return answered(async () => {
      checkKey(key);
      return this.#entry.through('write', ({ store, at }) => store.delete(at, key));
    });
  }

  async entries(prefix: string, after: string | undefined): Promise<StatePage> {
    return answered(async () => {
      checkPrefix(prefix);
      checkCursor(after);
      // Only the documented fields: an embedder's page may carry more, and none of it is the module's.
      const page = await this.#entry.through('read', ({ store, at }) => store.entries(at, prefix, after));
      return { entries: page.entries.map(({ key, value }) => ({ key, value })), next: page.next };
    });
  }

  async compareAndSet(key: string, expected: string | undefined, value: string): Promise<boolean> {
    return answered(async () => {
      checkKey(key);
      checkExpected(key, expected);
      checkValueSize(key, value);
      const swap: StateSwap = { key, expected, value };
      return this.#entry.through('write', ({ store, at }) => store.compareAndSet(at, swap));
    });
  }
}

export interface OpenHandle {
  readonly handle: CallCtx;
  /** The call has ended: every function of the handle refuses from now on. */
  close(): void;
}

export interface CallScope {
  /** jco's import object for the instance: `{ CallCtx }`. */
  readonly imports: Record<string, unknown>;
  /** `deadlineAt` is the instant (`Date.now()`) the call's time limit passes. */
  open(lending: Lending, deadlineAt?: number): OpenHandle;
}

export const EMPTY_STATE_ID = 'this call was lent a state with no state id, so it has no module state';

/** The store keeps its counts under the empty state id, so no call is lent that place. */
function placeable(lending: Lending): Lending {
  const { state } = lending;
  if (state.kind === 'refused' || state.place.at.stateId !== '') return lending;
  return { state: { kind: 'refused', why: EMPTY_STATE_ID }, run: lending.run };
}

/** One per instance. A handle is held as the object itself, never as a number,
 *  and its entry ends when the call does, whether or not the module still holds it. */
export function callScope(options: { log?: Pick<ModuleLog, 'error'> } = {}): CallScope {
  const { log = { error: (message: string) => console.error(message) } } = options;
  return {
    imports: { CallCtx },
    open(lending, deadlineAt) {
      const entry = new CallEntry(placeable(lending), log, deadlineAt);
      return { handle: new CallCtx(entry), close: () => entry.close() };
    },
  };
}

/** What is wrong with the versions of `lf:module/call-scope` among `names`, if anything. */
export function callScopeVersionRefusal(names: readonly string[]): string | undefined {
  for (const name of names) {
    const [imported, version] = name.split('@');
    if (imported === CALL_SCOPE && version !== CALL_SCOPE_VERSION) {
      return `imports ${CALL_SCOPE} at version ${version ?? '(none)'}, and this host lends it at version ${CALL_SCOPE_VERSION} (the one module-kit's world imports): build it against the module-kit this host is from`;
    }
  }
  return undefined;
}
