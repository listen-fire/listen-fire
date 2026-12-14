// The store a Node host lends a module's state from. The embedder supplies
// five calls over JSON text; `limitedModuleState` wraps them with the limits
// `listen-fire` keeps (crates/lf/src/module_state.rs) and keeps the counts of
// each state, module and tenant in the store itself, under the tenant's own
// place `{ tenant, stateId: '', module: '' }`.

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
export interface StateSwap {
  key: string;
  expected: string | undefined;
  value: string;
}

/** The embedder's store. Values are JSON text. `entries` answers keys starting
 *  with `prefix` in the order first written, after the cursor it gave, paged
 *  by PAGE_BYTES. `compareAndSet` writes only when the key holds a value
 *  sameJsonValue judges equal to `expected` (undefined: unset). */
export interface ModuleStateStore {
  get(at: StateAt, key: string): Promise<string | undefined>;
  set(at: StateAt, key: string, value: string): Promise<void>;
  delete(at: StateAt, key: string): Promise<void>;
  entries(at: StateAt, prefix: string, after: string | undefined): Promise<StatePage>;
  compareAndSet(at: StateAt, swap: StateSwap): Promise<boolean>;
}

export interface LimitedModuleState extends ModuleStateStore {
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

export const STATE_LIMITS: StateLimits = { stateKeys: 10_000, stateBytes: 16_777_216, moduleBytes: 67_108_864, tenantBytes: 268_435_456 };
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
      const afterPlace = after === undefined ? 0 : Number(after);
      if (!Number.isInteger(afterPlace)) throw new Error(`"${after}" is not a cursor this store gave`);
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

/** Whether the text opens more than MAX_DEPTH arrays or objects inside one
 *  another, reading strings as a JSON parser does, so it never undercounts. */
function nestsTooDeep(text: string): boolean {
  let depth = 0;
  let inString = false;
  let escaped = false;
  for (const char of text) {
    if (inString) {
      if (escaped) escaped = false;
      else if (char === '\\') escaped = true;
      else if (char === '"') inString = false;
      continue;
    }
    if (char === '"') inString = true;
    else if (char === '[' || char === '{') {
      depth += 1;
      if (depth > MAX_DEPTH) return true;
    } else if ((char === ']' || char === '}') && depth > 0) depth -= 1;
  }
  return false;
}

function checkJson(key: string, value: string): void {
  if (nestsTooDeep(value)) throw new Error(`the value of "${key}" is nested more than ${MAX_DEPTH} levels deep; a module state value may nest at most ${MAX_DEPTH}`);
  try {
    JSON.parse(value);
  } catch {
    throw new Error(`the value of "${key}" is not JSON`);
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

/** Writes `next(current)` to a count key as "write only if expected", again
 *  from a fresh read when another writer got there first. */
async function swapCount(store: ModuleStateStore, at: StateAt, key: string, next: (current: string | undefined) => string): Promise<void> {
  for (;;) {
    const current = await store.get(at, key);
    if (await store.compareAndSet(at, { key, expected: current, value: next(current) })) return;
  }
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
 *  a module and a tenant are held to. A write that grows a state adds to its
 *  counts before it writes and gives them back if the write fails, so a crash
 *  between the two leaves a count high, never low. */
export function limitedModuleState(store: ModuleStateStore, limits: StateLimits = STATE_LIMITS): LimitedModuleState {
  const queue = queueFor(store);

  function inQueue<T>(at: StateAt, work: () => Promise<T>): Promise<T> {
    const id = JSON.stringify([at.tenant, at.stateId, at.module]);
    const result = (queue.get(id) ?? Promise.resolve()).then(work);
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

  const adjustCounts = async (at: StateAt, change: Usage, only: { state: boolean }): Promise<void> => {
    const counts = countsAt(at.tenant);
    const apply = (usage: Usage): Usage => ({ keys: Math.max(0, usage.keys + change.keys), bytes: Math.max(0, usage.bytes + change.bytes) });
    if (only.state) await swapCount(store, counts, stateCountKey(at), (text) => JSON.stringify(apply(parseUsage(text))));
    else {
      await swapCount(store, counts, moduleCountKey(at.module), (text) => String(apply({ keys: 0, bytes: parseCount(text) }).bytes));
      await swapCount(store, counts, TENANT_COUNT_KEY, (text) => String(apply({ keys: 0, bytes: parseCount(text) }).bytes));
    }
  };

  const growState = async (at: StateAt, change: Usage): Promise<void> => {
    await swapCount(store, countsAt(at.tenant), stateCountKey(at), (text) => {
      const usage = parseUsage(text);
      const keys = usage.keys + change.keys;
      const bytes = usage.bytes + change.bytes;
      if (keys > limits.stateKeys || bytes > limits.stateBytes) {
        throw new Error(`this credential's state for ${at.module} would hold ${keys} keys and ${bytes} bytes; one state may hold ${limits.stateKeys} keys and ${limits.stateBytes} bytes`);
      }
      return JSON.stringify({ keys, bytes });
    });
  };

  const checkShareAndTenant = async (at: StateAt, grown: number): Promise<void> => {
    const counts = countsAt(at.tenant);
    const module = parseCount(await store.get(counts, moduleCountKey(at.module))) + grown;
    if (module > limits.moduleBytes) throw new Error(`${at.module} would hold ${module} bytes of this tenant's module state; one module may hold ${limits.moduleBytes}`);
    const tenant = parseCount(await store.get(counts, TENANT_COUNT_KEY)) + grown;
    if (tenant > limits.tenantBytes) throw new Error(`this tenant's module state would hold ${tenant} bytes; it may hold ${limits.tenantBytes}`);
  };

  /** One write of `value` to `key`, whose `perform` answers whether it wrote. */
  const writeKey = async (at: StateAt, key: string, value: string, perform: () => Promise<boolean>): Promise<boolean> => {
    const current = await store.get(at, key);
    const change: Usage = {
      keys: current === undefined ? 1 : 0,
      bytes: entryBytes(key, value) - (current === undefined ? 0 : entryBytes(key, current)),
    };
    if (change.bytes <= 0 && change.keys <= 0) {
      const wrote = await perform();
      if (wrote && change.bytes < 0) {
        await adjustCounts(at, change, { state: true });
        await adjustCounts(at, change, { state: false });
      }
      return wrote;
    }
    await growState(at, change);
    let wrote = false;
    try {
      await checkShareAndTenant(at, change.bytes);
      wrote = await perform();
    } finally {
      if (!wrote) await adjustCounts(at, { keys: -change.keys, bytes: -change.bytes }, { state: true });
    }
    if (wrote) await adjustCounts(at, change, { state: false });
    return wrote;
  };

  const deleteState = (at: StateAt): Promise<{ keys: number }> =>
    inQueue(at, async () => {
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
        // The count key goes before the module and tenant counts are lowered, so a
        // failure between the two leaves them high, never lowered twice by a repeat.
        await store.delete(counts, stateCountKey(at));
        const { bytes } = parseUsage(recorded);
        if (bytes > 0) await adjustCounts(at, { keys: 0, bytes: -bytes }, { state: false });
      }
      return { keys: keys.length };
    });

  return {
    get: (at, key) => store.get(at, key),
    entries: (at, prefix, after) => store.entries(at, prefix, after),

    async set(at, key, value) {
      checkJson(key, value);
      return inQueue(at, async () => {
        await writeKey(at, key, value, async () => {
          await store.set(at, key, value);
          return true;
        });
      });
    },

    delete(at, key) {
      return inQueue(at, async () => {
        const current = await store.get(at, key);
        if (current === undefined) return;
        await store.delete(at, key);
        const change = { keys: -1, bytes: -entryBytes(key, current) };
        await adjustCounts(at, change, { state: true });
        await adjustCounts(at, change, { state: false });
      });
    },

    async compareAndSet(at, swap) {
      checkJson(swap.key, swap.value);
      return inQueue(at, async () => {
        const current = await store.get(at, swap.key);
        const matches = current === undefined || swap.expected === undefined ? current === swap.expected : sameJsonText(current, swap.expected);
        if (!matches) return false;
        return writeKey(at, swap.key, swap.value, () => store.compareAndSet(at, swap));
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
