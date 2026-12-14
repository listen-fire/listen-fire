// A module's state must hold the same limits and refuse the same texts whether
// `listen-fire` (crates/lf/src/module_state.rs) or a Node host keeps it, because
// one case file runs through both. An embedder supplies only three store calls
// over JSON text; this file is where the limits and the counts they need come
// from, so no embedder re-implements them. The counts live in the store itself,
// under the tenant's own place `{ tenant, stateId: '', module: '' }`, and stay
// true with any number of processes over one store because every change, to a
// key or to a count, is a compare and set against the exact text read.

import { AsyncLocalStorage } from 'node:async_hooks';

import { sameJsonValue } from './kv_compare';

export interface StateAt {
  tenant: string;
  stateId: string;
  module: string;
}
export interface StateEntry {
  key: string;
  value: string;
}
export interface StatePage {
  entries: StateEntry[];
  next: string | undefined;
}
/** A module's compare and set: `expected` is compared as JSON. */
export interface StateSwap {
  key: string;
  expected: string | undefined;
  value: string;
}
/** The store's compare and set: `expected` is compared as text, and `value` undefined removes the key. */
export interface StoreSwap {
  key: string;
  expected: string | undefined;
  value: string | undefined;
}

/** The embedder's store. Values are JSON text, and `get` and `entries` answer
 *  exactly the text written (`checkModuleStateStore` checks a store for this
 *  and the rest). `entries` answers keys starting with `prefix` in the order
 *  first written, after the cursor it gave, paged by PAGE_BYTES; a cursor
 *  neither skips nor repeats a key that stays while others are removed. */
export interface ModuleStateStore {
  get(at: StateAt, key: string): Promise<string | undefined>;
  entries(at: StateAt, prefix: string, after: string | undefined): Promise<StatePage>;
  /** Writes `value`, or removes the key when `value` is undefined, only when
   *  the key holds exactly the text `expected` (undefined: unset). Answers whether it did. */
  compareAndSet(at: StateAt, swap: StoreSwap): Promise<boolean>;
}

/** A refusal the module is told in these words: a limit, a value that is not JSON, a cursor the store never gave.
 *  Any other error a store call throws stays with the host (see `component_state_host.ts`). */
export class StateRefusal extends Error {}

/** What a call's handle reaches: a module's five functions, with the limits. */
export interface ModuleStateCalls {
  get(at: StateAt, key: string): Promise<string | undefined>;
  set(at: StateAt, key: string, value: string): Promise<void>;
  delete(at: StateAt, key: string): Promise<void>;
  entries(at: StateAt, prefix: string, after: string | undefined): Promise<StatePage>;
  compareAndSet(at: StateAt, swap: StateSwap): Promise<boolean>;
}

export interface LimitedModuleState extends ModuleStateCalls {
  /** Every key of one state, and its counts. A state with nothing under it deletes 0. */
  deleteState(at: StateAt): Promise<{ keys: number }>;
  /** Every state kept for `module` in `tenant`, under every state id. */
  deleteModuleState(of: { tenant: string; module: string }): Promise<{ keys: number; states: number }>;
}

export interface StateLimits {
  stateKeys: number;
  stateBytes: number;
  moduleBytes: number;
  tenantBytes: number;
}

export const STATE_LIMITS: Readonly<StateLimits> = Object.freeze({ stateKeys: 10_000, stateBytes: 16_777_216, moduleBytes: 67_108_864, tenantBytes: 268_435_456 });
export const KEY_BYTES = 512;
export const VALUE_BYTES = 262_144;
export const CURSOR_BYTES = 64;
export const MAX_DEPTH = 128;
export const PAGE_BYTES = 1_048_576;

export function utf8Bytes(text: string): number {
  return Buffer.byteLength(text, 'utf8');
}

/** Whether two JSON texts hold the same value as sameJsonValue judges it; a
 *  text that is not JSON is the same as nothing. */
export function sameJsonText(stored: string, expected: string): boolean {
  try {
    return sameJsonValue(JSON.parse(stored), JSON.parse(expected));
  } catch {
    return false;
  }
}

interface MemoryState {
  entries: Map<string, { value: string; place: number }>;
  nextPlace: number;
}

const I64_MIN = -9_223_372_036_854_775_808n;
const I64_MAX = 9_223_372_036_854_775_807n;

/** What Rust's `parse::<i64>` accepts: an optional sign, decimal digits, the i64 range. */
const isCursor = (text: string): boolean => /^[+-]?[0-9]+$/.test(text) && BigInt(text) >= I64_MIN && BigInt(text) <= I64_MAX;

/** A store held in this process's memory, for tests and for an embedder with
 *  nothing better; it keeps nothing across restarts. */
export function memoryModuleState(): ModuleStateStore {
  const states = new Map<string, MemoryState>();
  const existing = (at: StateAt): MemoryState | undefined => states.get(JSON.stringify([at.tenant, at.stateId, at.module]));
  const open = (at: StateAt): MemoryState => {
    const id = JSON.stringify([at.tenant, at.stateId, at.module]);
    const found = states.get(id);
    if (found) return found;
    const made: MemoryState = { entries: new Map(), nextPlace: 1 };
    states.set(id, made);
    return made;
  };
  const write = (at: StateAt, key: string, value: string): void => {
    const state = open(at);
    const held = state.entries.get(key);
    if (held) held.value = value;
    else state.entries.set(key, { value, place: state.nextPlace++ });
  };
  return {
    async get(at, key) {
      return existing(at)?.entries.get(key)?.value;
    },
    async set(at, key, value) {
      write(at, key, value);
    },
    async delete(at, key) {
      existing(at)?.entries.delete(key);
    },
    async entries(at, prefix, after) {
      const state = existing(at);
      if (after !== undefined && !isCursor(after)) throw new StateRefusal(`"${after}" is not a cursor this module state gave`);
      const afterPlace = after === undefined ? 0 : Number(after);
      const page: StateEntry[] = [];
      let bytes = 0;
      let last = 0;
      for (const [key, held] of state?.entries ?? []) {
        if (held.place <= afterPlace || !key.startsWith(prefix)) continue;
        const size = utf8Bytes(key) + utf8Bytes(held.value);
        if (page.length > 0 && bytes + size > PAGE_BYTES) return { entries: page, next: String(last) };
        page.push({ key, value: held.value });
        bytes += size;
        last = held.place;
      }
      return { entries: page, next: undefined };
    },
    async compareAndSet(at, swap) {
      const stored = existing(at)?.entries.get(swap.key)?.value;
      const same = stored === undefined || swap.expected === undefined ? stored === swap.expected : sameJsonText(stored, swap.expected);
      if (!same) return false;
      write(at, swap.key, swap.value);
      return true;
    },
  };
}

const isHighSurrogate = (unit: number): boolean => unit >= 0xd800 && unit <= 0xdbff;
const isLowSurrogate = (unit: number): boolean => unit >= 0xdc00 && unit <= 0xdfff;
const escapedUnit = (text: string, at: number): number => (text.startsWith('\\u', at) ? Number.parseInt(text.slice(at + 2, at + 6), 16) : Number.NaN);

/** Walks the text as a JSON parser reads it. 'too deep': it opens more than
 *  MAX_DEPTH arrays or objects inside one another (never undercounted).
 *  'only in Node': what `serde_json` refuses and JSON.parse accepts, a number
 *  past the double range or a lone surrogate, raw or escaped. Read on the text,
 *  not the parsed value, because a duplicate key's last member hides the first. */
function scanJson(text: string): 'too deep' | 'only in Node' | undefined {
  let depth = 0;
  let inString = false;
  let onlyInNode = false;
  for (let at = 0; at < text.length; ) {
    const unit = text.charCodeAt(at);
    if (isHighSurrogate(unit) && isLowSurrogate(text.charCodeAt(at + 1))) {
      at += 2;
      continue;
    }
    if (isHighSurrogate(unit) || isLowSurrogate(unit)) onlyInNode = true;
    const char = text[at];
    if (inString) {
      if (char === '"') inString = false;
      if (char !== '\\') {
        at += 1;
        continue;
      }
      const escaped = escapedUnit(text, at);
      if (isHighSurrogate(escaped) && isLowSurrogate(escapedUnit(text, at + 6))) at += 12;
      else if (isHighSurrogate(escaped) || isLowSurrogate(escaped)) {
        onlyInNode = true;
        at += 6;
      } else at += 2;
      continue;
    }
    if (char === '-' || (char >= '0' && char <= '9')) {
      const number = /^[-+0-9.eE]+/.exec(text.slice(at))?.[0] ?? char;
      if (!Number.isFinite(Number(number))) onlyInNode = true;
      at += number.length;
      continue;
    }
    if (char === '"') inString = true;
    else if (char === '[' || char === '{') {
      depth += 1;
      if (depth > MAX_DEPTH) return 'too deep';
    } else if ((char === ']' || char === '}') && depth > 0) depth -= 1;
    at += 1;
  }
  return onlyInNode ? 'only in Node' : undefined;
}

function checkJson(key: string, value: string): void {
  const scanned = scanJson(value);
  if (scanned === 'too deep') throw new StateRefusal(`the value of "${key}" is nested more than ${MAX_DEPTH} levels deep; a module state value may nest at most ${MAX_DEPTH}`);
  if (scanned === 'only in Node' || !parsesAsJson(value)) throw new StateRefusal(`the value of "${key}" is not JSON`);
}

function parsesAsJson(text: string): boolean {
  try {
    JSON.parse(text);
    return true;
  } catch {
    return false;
  }
}

interface Usage {
  keys: number;
  bytes: number;
}

function parseUsage(text: string | undefined): Usage {
  if (text === undefined) return { keys: 0, bytes: 0 };
  const parsed: unknown = JSON.parse(text);
  const keys: unknown = Reflect.get(Object(parsed), 'keys');
  const bytes: unknown = Reflect.get(Object(parsed), 'bytes');
  if (typeof keys !== 'number' || typeof bytes !== 'number') throw new Error(`a module state count is not {"keys":n,"bytes":n}: ${text}`);
  return { keys, bytes };
}

function parseCount(text: string | undefined): number {
  if (text === undefined) return 0;
  const count = Number(text);
  if (!Number.isFinite(count)) throw new Error(`a module state count is not a number: ${text}`);
  return count;
}

const entryBytes = (key: string, value: string): number => utf8Bytes(key) + utf8Bytes(value);
const stateCountKey = (at: StateAt): string => `state:${JSON.stringify([at.stateId, at.module])}`;
const moduleCountKey = (module: string): string => `module:${module}`;
const TENANT_COUNT_KEY = 'tenant';
const countsAt = (tenant: string): StateAt => ({ tenant, stateId: '', module: '' });

const SWAP_TRIES = 100;

/** A count's compare and set answered false every time: no store error, and
 *  nothing written, so what a caller added before it can be given back. */
class SwapGaveUp extends Error {}

/** The three counts a write moves. A module's and a tenant's hold bytes only. */
type Level = 'tenant' | 'module' | 'state';

// The store moves one count per call, so between calls the counts disagree,
// and a failure can leave them so. The order makes the disagreement always a
// count above what lies under it, never below: a growth is added to the tenant,
// then the module, then the state, and only then written; a shrink is written,
// then lowered from the state, to the module, to the tenant. So a state's count
// never runs ahead of its module's, nor a module's ahead of its tenant's, and
// a write that fails part way leaves the counts it already moved high.
const WIDEST_FIRST: readonly Level[] = ['tenant', 'module', 'state'];
const NARROWEST_FIRST: readonly Level[] = ['state', 'module', 'tenant'];

const COUNT_KEYS: Record<Level, (at: StateAt) => string> = {
  tenant: () => TENANT_COUNT_KEY,
  module: (at) => moduleCountKey(at.module),
  state: stateCountKey,
};

const readCount = (level: Level, text: string | undefined): Usage => (level === 'state' ? parseUsage(text) : { keys: 0, bytes: parseCount(text) });
const writeCount = (level: Level, usage: Usage): string => (level === 'state' ? JSON.stringify(usage) : String(usage.bytes));
const plus = (usage: Usage, change: Usage): Usage => ({ keys: Math.max(0, usage.keys + change.keys), bytes: Math.max(0, usage.bytes + change.bytes) });
const minus = (usage: Usage): Usage => ({ keys: -usage.keys, bytes: -usage.bytes });

/** Rust keeps its counts in a table of their own, so an empty state id and an
 *  empty module name cannot reach them there; here that pair would be the
 *  counts' own place, and a key named `tenant` would be a count. */
function checkPlace(at: StateAt): void {
  if (at.stateId === '' && at.module === '') throw new StateRefusal('a state with an empty state id and an empty module name would share its place with the counts the host keeps');
}

/** What a module is told for a function it uses after its call ended. */
export const CALL_ENDED = 'this call has ended';

const callEnds = new AsyncLocalStorage<() => boolean>();

/** Runs `work` as part of a call that `ended` tells the end of: a write it
 *  makes that is still waiting in this file's queue when the call ends is
 *  refused, not written. */
export function whileCallLasts<T>(ended: () => boolean, work: () => T): T {
  return callEnds.run(ended, work);
}

/** One write queue per underlying store, so two wrappers of one store share it. */
const WRITE_QUEUES = new WeakMap<ModuleStateStore, Map<string, Promise<void>>>();

function queueFor(store: ModuleStateStore): Map<string, Promise<void>> {
  const found = WRITE_QUEUES.get(store);
  if (found) return found;
  const made = new Map<string, Promise<void>>();
  WRITE_QUEUES.set(store, made);
  return made;
}

/** Wraps an embedder's store with the limits, and keeps the counts a state,
 *  a module and a tenant are held to: never below what they hold, whatever
 *  store call fails, and equal to it when none does. */
export function limitedModuleState(store: ModuleStateStore, limits: Readonly<StateLimits> = STATE_LIMITS): LimitedModuleState {
  const queue = queueFor(store);

  function inQueue<T>(at: StateAt, work: () => Promise<T>): Promise<T> {
    const id = JSON.stringify([at.tenant, at.stateId, at.module]);
    const ended = callEnds.getStore();
    const result = (queue.get(id) ?? Promise.resolve()).then(() => {
      // Checked when the work's turn comes, which can be long after it was asked for.
      if (ended?.()) throw new StateRefusal(CALL_ENDED);
      return work();
    });
    const tail = result.then(
      () => undefined,
      () => undefined,
    );
    queue.set(id, tail);
    void tail.then(() => {
      if (queue.get(id) === tail) queue.delete(id);
    });
    return result;
  }

  const overLimit = (at: StateAt, check: { level: Level; held: Usage }): string | undefined => {
    const { level, held } = check;
    switch (level) {
      case 'state':
        if (held.keys <= limits.stateKeys && held.bytes <= limits.stateBytes) return undefined;
        return `this credential's state for ${at.module} would hold ${held.keys} keys and ${held.bytes} bytes; one state may hold ${limits.stateKeys} keys and ${limits.stateBytes} bytes`;
      case 'module':
        return held.bytes <= limits.moduleBytes ? undefined : `${at.module} would hold ${held.bytes} bytes of this tenant's module state; one module may hold ${limits.moduleBytes}`;
      case 'tenant':
        return held.bytes <= limits.tenantBytes ? undefined : `this tenant's module state would hold ${held.bytes} bytes; it may hold ${limits.tenantBytes}`;
      default:
        level satisfies never;
        return undefined;
    }
  };

  /** Moves one count by "write only if expected", again from a fresh read when
   *  another writer got there first. With `limited`, a count the change would
   *  take past its limit is left as it is, and the refusal is answered: the
   *  limit is checked in the same compare and set that adds to the count, so
   *  two writes at once cannot both pass it. */
  const moveCount = async (at: StateAt, move: { level: Level; change: Usage; limited: boolean }): Promise<string | undefined> => {
    const counts = countsAt(at.tenant);
    const key = COUNT_KEYS[move.level](at);
    for (let tries = 0; tries < SWAP_TRIES; tries += 1) {
      const current = await store.get(counts, key);
      const held = plus(readCount(move.level, current), move.change);
      const refusal = move.limited ? overLimit(at, { level: move.level, held }) : undefined;
      if (refusal !== undefined) return refusal;
      if (await store.compareAndSet(counts, { key, expected: current, value: writeCount(move.level, held) })) return undefined;
    }
    throw new SwapGaveUp(`the store never accepted the count "${key}" in ${SWAP_TRIES} tries`);
  };

  /** Lowers `levels` by `freed`, from the state outward. */
  const lower = async (at: StateAt, lowering: { freed: Usage; levels?: readonly Level[] }): Promise<void> => {
    for (const level of lowering.levels ?? NARROWEST_FIRST) await moveCount(at, { level, change: minus(lowering.freed), limited: false });
  };

  /** Rust checks the state, then the module's share, then the tenant, so when
   *  one write would pass more than one limit, the narrowest is the one named. */
  const narrowestRefusal = async (at: StateAt, refused: { level: Level; text: string; grown: Usage }): Promise<string> => {
    for (const level of NARROWEST_FIRST) {
      if (level === refused.level) break;
      // A count that cannot be read must not replace the refusal already in hand.
      const text = await store
        .get(countsAt(at.tenant), COUNT_KEYS[level](at))
        .then((current) => overLimit(at, { level, held: plus(readCount(level, current), refused.grown) }))
        .catch(() => undefined);
      if (text !== undefined) return text;
    }
    return refused.text;
  };

  /** Adds a growth to the counts before it is written. A refusal gives back
   *  what was added (a give back that fails leaves a count high, and the
   *  refusal is still the error), and so does a count that never accepted a
   *  swap, which wrote nothing; a store error gives back nothing, because the
   *  store promises nothing about a call that throws. */
  const reserve = async (at: StateAt, grown: Usage): Promise<void> => {
    const added: Level[] = [];
    const giveBack = () => lower(at, { freed: grown, levels: NARROWEST_FIRST.filter((each) => added.includes(each)) }).catch(() => undefined);
    for (const level of WIDEST_FIRST) {
      const refusal = await moveCount(at, { level, change: grown, limited: true }).catch(async (error: unknown) => {
        if (error instanceof SwapGaveUp) await giveBack();
        throw error;
      });
      if (refusal === undefined) {
        added.push(level);
        continue;
      }
      await giveBack();
      throw new StateRefusal(await narrowestRefusal(at, { level, text: refusal, grown }));
    }
  };

  /** One write of `value` to `key`, whose `perform` answers whether it wrote. */
  const writeKey = async (at: StateAt, write: { key: string; value: string; perform: () => Promise<boolean> }): Promise<boolean> => {
    const { key, value, perform } = write;
    const current = await store.get(at, key);
    const change: Usage = {
      keys: current === undefined ? 1 : 0,
      bytes: entryBytes(key, value) - (current === undefined ? 0 : entryBytes(key, current)),
    };
    const grows = change.keys > 0 || change.bytes > 0;
    if (grows) await reserve(at, change);
    // A throw out of `perform` is not given back: ModuleStateStore promises nothing
    // about a call that throws (it may have written first), so only a plain
    // `false` from compareAndSet is known not to have written.
    const wrote = await perform();
    if (wrote && change.bytes < 0) await lower(at, { freed: minus(change) });
    if (!wrote && grows) await lower(at, { freed: change });
    return wrote;
  };

  const deleteState = async (at: StateAt): Promise<{ keys: number }> => {
    checkPlace(at);
    return inQueue(at, async () => {
      const keys: string[] = [];
      for (let after: string | undefined; ; ) {
        const page = await store.entries(at, '', after);
        keys.push(...page.entries.map((entry) => entry.key));
        if (page.next === undefined) break;
        after = page.next;
      }
      for (const key of keys) await store.delete(at, key);
      const counts = countsAt(at.tenant);
      const recorded = await store.get(counts, stateCountKey(at));
      if (recorded !== undefined) {
        // The state's count is the narrowest, so it goes first, by deleting its key;
        // a failure after that leaves the module and tenant counts high, and a repeat
        // does not lower them twice, though it also never lowers them again.
        await store.delete(counts, stateCountKey(at));
        const { bytes } = parseUsage(recorded);
        if (bytes > 0) await lower(at, { freed: { keys: 0, bytes }, levels: ['module', 'tenant'] });
      }
      return { keys: keys.length };
    });
  };

  return {
    get: async (at, key) => {
      checkPlace(at);
      return store.get(at, key);
    },
    entries: async (at, prefix, after) => {
      checkPlace(at);
      return store.entries(at, prefix, after);
    },

    async set(at, key, value) {
      checkPlace(at);
      checkJson(key, value);
      return inQueue(at, async () => {
        await writeKey(at, {
          key,
          value,
          perform: async () => {
            await store.set(at, key, value);
            return true;
          },
        });
      });
    },

    async delete(at, key) {
      checkPlace(at);
      return inQueue(at, async () => {
        const current = await store.get(at, key);
        if (current === undefined) return;
        await store.delete(at, key);
        await lower(at, { freed: { keys: 1, bytes: entryBytes(key, current) } });
      });
    },

    async compareAndSet(at, swap) {
      checkPlace(at);
      checkJson(swap.key, swap.value);
      return inQueue(at, async () => {
        const current = await store.get(at, swap.key);
        const matches = current === undefined || swap.expected === undefined ? current === swap.expected : sameJsonText(current, swap.expected);
        if (!matches) return false;
        return writeKey(at, { key: swap.key, value: swap.value, perform: () => store.compareAndSet(at, swap) });
      });
    },

    deleteState,

    async deleteModuleState({ tenant, module }) {
      const counts = countsAt(tenant);
      const owners: StateAt[] = [];
      for (let after: string | undefined; ; ) {
        const page = await store.entries(counts, 'state:', after);
        for (const { key } of page.entries) {
          const owner: unknown = JSON.parse(key.slice('state:'.length));
          if (Array.isArray(owner) && owner[1] === module && typeof owner[0] === 'string') owners.push({ tenant, stateId: owner[0], module });
        }
        if (page.next === undefined) break;
        after = page.next;
      }
      let keys = 0;
      for (const owner of owners) keys += (await deleteState(owner)).keys;
      return { keys, states: owners.length };
    },
  };
}
