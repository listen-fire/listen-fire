// A module's state must hold the same limits and refuse the same texts whether
// `listen-fire` (crates/lf/src/module_state.rs) or a Node host keeps it, because
// one case file runs through both. The embedder's store checks the limits inside
// each write, in the one step that writes, because counts kept beside a store
// by several store calls drift once several processes share it. The kit keeps
// no counts: it checks what a module sends, makes the refusal texts from the
// store's answers, and ships stores that do the counting (`memoryModuleState`
// here, `postgresModuleState` in state_postgres.ts) and a check for any other
// (`checkModuleStateStore` in module_state_check.ts).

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

export interface StateLimits {
  stateKeys: number;
  stateBytes: number;
  moduleBytes: number;
  tenantBytes: number;
}

/** One change to one key, with the limits it is held to. */
export interface StateWrite {
  key: string;
  /** Undefined removes the key. */
  value: string | undefined;
  /** Absent: write whatever the key holds. Present: write only when the key
   *  holds exactly the text `expected` (undefined: unset). */
  only: { expected: string | undefined } | undefined;
  limits: StateLimits;
  /** Whether the call this write serves has ended. A store sends no write for
   *  which it answers true, and asks as late as it can: right before it sends. */
  ended: () => boolean;
}

/** What a delete deletes, and whether the call it serves has ended, as `StateWrite.ended`. */
export interface StateDelete {
  tenant: string;
  ended: () => boolean;
}

/** What a write did. A refusal names the narrowest limit the write would pass
 *  and what the state, the module or the tenant would then hold. */
export type WriteAnswer =
  | { kind: 'written' }
  | { kind: 'changed'; current: string | undefined }
  | { kind: 'refused'; limit: 'state'; keys: number; bytes: number }
  | { kind: 'refused'; limit: 'module' | 'tenant'; bytes: number };

/** The embedder's store. Each call is one step: no other call of any process
 *  acts inside it. `write` checks the limits as Rust's host does, in its order,
 *  in the same step that writes, and keeps the exact text given. `entries`
 *  answers keys starting with `prefix` (as text, not a pattern) in the order
 *  first written, after the cursor it gave, at most PAGE_BYTES a page unless
 *  its first entry alone is larger; a cursor neither skips nor repeats a key
 *  that stays while others are removed. A size is the UTF-8 bytes of the key
 *  plus those of the value. A write or delete whose call has ended is not sent:
 *  the store throws `new StateRefusal(CALL_ENDED)` instead. A statement already
 *  sent is the database's, and may commit after the module was answered.
 *  `checkModuleStateStore` checks a store for all of it. */
export interface ModuleStateStore {
  get(at: StateAt, key: string): Promise<string | undefined>;
  entries(at: StateAt, prefix: string, after: string | undefined): Promise<StatePage>;
  write(at: StateAt, change: StateWrite): Promise<WriteAnswer>;
  /** Every key and count of the state id, in every module of the tenant. */
  deleteState(of: StateDelete & { stateId: string }): Promise<{ keys: number }>;
  /** Every key and count of the module in the tenant, under every state id. */
  deleteModule(of: StateDelete & { module: string }): Promise<{ keys: number; states: number }>;
  /** Optional: whether the database ends a call that runs too long. The check
   *  fails a store that answers false, because a call that never ends holds one
   *  of the process's turns. */
  boundsCalls?(): Promise<boolean>;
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
  /** Every key of the state id, in every module, as Rust's `delete_state`. */
  deleteState(of: { tenant: string; stateId: string }): Promise<{ keys: number }>;
  /** Every state kept for `module` in `tenant`, under every state id. */
  deleteModuleState(of: { tenant: string; module: string }): Promise<{ keys: number; states: number }>;
}

export const STATE_LIMITS: Readonly<StateLimits> = Object.freeze({ stateKeys: 10_000, stateBytes: 16_777_216, moduleBytes: 67_108_864, tenantBytes: 268_435_456 });
export const KEY_BYTES = 512;
export const VALUE_BYTES = 262_144;
export const CURSOR_BYTES = 64;
export const MAX_DEPTH = 128;
export const PAGE_BYTES = 1_048_576;
/** A tenant, a state id and a module name: with a 512 byte key they stay under a Postgres index row's limit. */
export const PLACE_BYTES = 256;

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

const I64_MIN = -9_223_372_036_854_775_808n;
const I64_MAX = 9_223_372_036_854_775_807n;

/** What Rust's `parse::<i64>` accepts: an optional sign, decimal digits, the i64 range. */
export const isCursor = (text: string): boolean => /^[+-]?[0-9]+$/.test(text) && BigInt(text) >= I64_MIN && BigInt(text) <= I64_MAX;

export const notACursor = (text: string): string => `"${text}" is not a cursor this module state gave`;

/** U+0000, or half of a surrogate pair standing alone: a Postgres text column refuses the first, and UTF-8 cannot carry the second. */
const UNSTORABLE = /\u0000|[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/;
export const unstorable = (text: string): boolean => UNSTORABLE.test(text);

/** Why a key is refused, if it is: sizes first, as Rust checks them. */
export function keyRefusal(key: string): string | undefined {
  const n = utf8Bytes(key);
  if (n < 1 || n > KEY_BYTES) return `a module state key is 1 to ${KEY_BYTES} bytes; this one is ${n}`;
  if (unstorable(key)) return 'a module state key may not hold U+0000 or a lone surrogate';
  return undefined;
}

export function valueSizeRefusal(key: string, value: string): string | undefined {
  const n = utf8Bytes(value);
  return n > VALUE_BYTES ? `the value of "${key}" is ${n} bytes; a module state value may be at most ${VALUE_BYTES} bytes` : undefined;
}

export function prefixRefusal(prefix: string): string | undefined {
  const n = utf8Bytes(prefix);
  return n > KEY_BYTES ? `a module state prefix is at most ${KEY_BYTES} bytes; this one is ${n}` : undefined;
}

export function cursorRefusal(after: string | undefined): string | undefined {
  const n = after === undefined ? 0 : utf8Bytes(after);
  return n > CURSOR_BYTES ? `a module state cursor is at most ${CURSOR_BYTES} bytes; this one is ${n}` : undefined;
}

export function expectedRefusal(key: string, expected: string | undefined): string | undefined {
  const n = expected === undefined ? 0 : utf8Bytes(expected);
  return n > VALUE_BYTES ? `the expected value of "${key}" is ${n} bytes; a module state value may be at most ${VALUE_BYTES} bytes` : undefined;
}

const entryBytes = (key: string, value: string): number => utf8Bytes(key) + utf8Bytes(value);

interface Usage {
  keys: number;
  bytes: number;
  nextPlace: number;
}

interface MemoryState {
  at: StateAt;
  usage: Usage;
  entries: Map<string, { value: string; place: number }>;
}

/** The memory store refuses what a Postgres text column cannot hold, so a
 *  caller that skips the wrapper sees it fail here as it would there. */
function refuseUnstorable(...texts: Array<string | undefined>): void {
  if (texts.some((text) => text !== undefined && unstorable(text))) throw new Error('the memory module state store refuses U+0000 and a lone surrogate, as a Postgres text column does');
}

const refuseUnstorableAt = (at: StateAt): void => refuseUnstorable(at.tenant, at.stateId, at.module);

/** A store held in this process's memory, for tests and for an embedder with
 *  nothing better; it keeps nothing across restarts. Each call does all its
 *  work before it first waits, so no other call acts inside it. */
export function memoryModuleState(): ModuleStateStore {
  const states = new Map<string, MemoryState>();
  // Kept beside the states, so a growing write does not sum every state of the tenant.
  const moduleTotals = new Map<string, number>();
  const tenantTotals = new Map<string, number>();
  const idOf = (at: StateAt): string => JSON.stringify([at.tenant, at.stateId, at.module]);
  const moduleOf = (at: StateAt): string => JSON.stringify([at.tenant, at.module]);
  const add = (totals: Map<string, number>, id: string, bytes: number): void => {
    const total = (totals.get(id) ?? 0) + bytes;
    if (total === 0) totals.delete(id);
    else totals.set(id, total);
  };
  const grow = (at: StateAt, bytes: number): void => {
    add(moduleTotals, moduleOf(at), bytes);
    add(tenantTotals, at.tenant, bytes);
  };
  const remove = (holds: (state: StateAt) => boolean): { keys: number; states: number } => {
    let keys = 0;
    let removed = 0;
    for (const [id, state] of states) {
      if (!holds(state.at)) continue;
      keys += state.entries.size;
      removed += 1;
      grow(state.at, -state.usage.bytes);
      states.delete(id);
    }
    return { keys, states: removed };
  };
  const refuseEnded = (ended: () => boolean): void => {
    if (ended()) throw new StateRefusal(CALL_ENDED);
  };

  const write = (at: StateAt, change: StateWrite): WriteAnswer => {
    refuseEnded(change.ended);
    refuseUnstorableAt(at);
    refuseUnstorable(change.key, change.value, change.only?.expected);
    const id = idOf(at);
    const found = states.get(id);
    const held = found?.entries.get(change.key);
    if (change.only !== undefined && held?.value !== change.only.expected) return { kind: 'changed', current: held?.value };
    if (change.value === undefined) {
      if (found !== undefined && held !== undefined) {
        const freed = entryBytes(change.key, held.value);
        found.entries.delete(change.key);
        found.usage.keys -= 1;
        found.usage.bytes -= freed;
        grow(at, -freed);
      }
      return { kind: 'written' };
    }
    const usage = found?.usage ?? { keys: 0, bytes: 0, nextPlace: 1 };
    const keys = usage.keys + (held === undefined ? 1 : 0);
    const bytes = usage.bytes - (held === undefined ? 0 : entryBytes(change.key, held.value)) + entryBytes(change.key, change.value);
    const { limits } = change;
    if (keys > limits.stateKeys || bytes > limits.stateBytes) return { kind: 'refused', limit: 'state', keys, bytes };
    const grown = bytes - usage.bytes;
    if (grown > 0) {
      const module = (moduleTotals.get(moduleOf(at)) ?? 0) + grown;
      if (module > limits.moduleBytes) return { kind: 'refused', limit: 'module', bytes: module };
      const tenant = (tenantTotals.get(at.tenant) ?? 0) + grown;
      if (tenant > limits.tenantBytes) return { kind: 'refused', limit: 'tenant', bytes: tenant };
    }
    const state = found ?? { at: { ...at }, usage, entries: new Map() };
    states.set(id, state);
    if (held === undefined) {
      state.entries.set(change.key, { value: change.value, place: state.usage.nextPlace });
      state.usage.nextPlace += 1;
    } else held.value = change.value;
    state.usage.keys = keys;
    state.usage.bytes = bytes;
    grow(at, grown);
    return { kind: 'written' };
  };

  return {
    async get(at, key) {
      refuseUnstorableAt(at);
      refuseUnstorable(key);
      return states.get(idOf(at))?.entries.get(key)?.value;
    },
    async entries(at, prefix, after) {
      refuseUnstorableAt(at);
      refuseUnstorable(prefix);
      if (after !== undefined && !isCursor(after)) throw new StateRefusal(notACursor(after));
      const afterPlace = after === undefined ? Number.NEGATIVE_INFINITY : Number(after);
      const page: StateEntry[] = [];
      let bytes = 0;
      let last = 0;
      for (const [key, held] of states.get(idOf(at))?.entries ?? []) {
        if (held.place <= afterPlace || !key.startsWith(prefix)) continue;
        const size = entryBytes(key, held.value);
        if (page.length > 0 && bytes + size > PAGE_BYTES) return { entries: page, next: String(last) };
        page.push({ key, value: held.value });
        bytes += size;
        last = held.place;
      }
      return { entries: page, next: undefined };
    },
    async write(at, change) {
      return write(at, change);
    },
    async deleteState({ tenant, stateId, ended }) {
      refuseEnded(ended);
      refuseUnstorable(tenant, stateId);
      return { keys: remove((state) => state.tenant === tenant && state.stateId === stateId).keys };
    },
    async deleteModule({ tenant, module, ended }) {
      refuseEnded(ended);
      refuseUnstorable(tenant, module);
      return remove((state) => state.tenant === tenant && state.module === module);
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

function parsesAsJson(text: string): boolean {
  try {
    JSON.parse(text);
    return true;
  } catch {
    return false;
  }
}

function checkValue(key: string, value: string): void {
  const size = valueSizeRefusal(key, value);
  if (size !== undefined) throw new StateRefusal(size);
  const scanned = scanJson(value);
  if (scanned === 'too deep') throw new StateRefusal(`the value of "${key}" is nested more than ${MAX_DEPTH} levels deep; a module state value may nest at most ${MAX_DEPTH}`);
  if (scanned === 'only in Node' || !parsesAsJson(value)) throw new StateRefusal(`the value of "${key}" is not JSON`);
}

function refuseIf(refusal: string | undefined): void {
  if (refusal !== undefined) throw new StateRefusal(refusal);
}

/** The host names the tenant, the state id and the module, so text the store
 *  cannot hold there is the host's mistake: an Error, not a refusal. */
function checkName(what: string, text: string): void {
  const n = utf8Bytes(text);
  if (n > PLACE_BYTES) throw new Error(`a module state ${what} is at most ${PLACE_BYTES} bytes; this one is ${n}`);
  if (unstorable(text)) throw new Error(`a module state ${what} may not hold U+0000 or a lone surrogate`);
}

function checkPlace(at: StateAt): void {
  checkName('tenant', at.tenant);
  checkName('id', at.stateId);
  checkName('module', at.module);
}

/** What a module is told for a function it uses after its call ended. */
export const CALL_ENDED = 'this call has ended';

const callEnds = new AsyncLocalStorage<() => boolean>();

/** What a write made outside any call is handed as its `ended`: a delete at disconnect, say. */
export const notEnded = (): boolean => false;

/** Runs `work` as part of a call that `ended` tells the end of: every store
 *  write the wrapper makes for it, a compareAndSet's second write too, is
 *  refused once the call has ended. */
export function whileCallLasts<T>(ended: () => boolean, work: () => T): T {
  return callEnds.run(ended, work);
}

function refusalText(at: StateAt, answer: Extract<WriteAnswer, { kind: 'refused' }>, limits: Readonly<StateLimits>): string {
  switch (answer.limit) {
    case 'state':
      return `this credential's state for ${at.module} would hold ${answer.keys} keys and ${answer.bytes} bytes; one state may hold ${limits.stateKeys} keys and ${limits.stateBytes} bytes`;
    case 'module':
      return `${at.module} would hold ${answer.bytes} bytes of this tenant's module state; one module may hold ${limits.moduleBytes}`;
    case 'tenant':
      return `this tenant's module state would hold ${answer.bytes} bytes; it may hold ${limits.tenantBytes}`;
    default:
      answer satisfies never;
      throw new Error(`the module state store refused by a limit this kit does not know: ${JSON.stringify(answer)}`);
  }
}

/** Wraps an embedder's store: what a module sends is checked before the store
 *  is called, the store's answers become the texts Rust's host answers, and no
 *  write starts once its call has ended. */
export function limitedModuleState(store: ModuleStateStore, options: { limits?: Readonly<StateLimits> } = {}): LimitedModuleState {
  const limits = options.limits ?? STATE_LIMITS;

  /** The end of the call is read with nothing awaited between it and the store
   *  call, and handed to the store, which reads it again before it sends. */
  const writeNow = <T>(write: (ended: () => boolean) => Promise<T>): Promise<T> => {
    const ended = callEnds.getStore() ?? notEnded;
    if (ended()) return Promise.reject(new StateRefusal(CALL_ENDED));
    return write(ended);
  };

  const write = (at: StateAt, change: Omit<StateWrite, 'limits' | 'ended'>): Promise<WriteAnswer> => writeNow((ended) => store.write(at, { ...change, limits: { ...limits }, ended }));

  /** A set or a removal: the store never answers `changed` to a write with no `only`. */
  const plainWrite = async (at: StateAt, change: { key: string; value: string | undefined }): Promise<void> => {
    const answer = await write(at, { ...change, only: undefined });
    switch (answer.kind) {
      case 'written':
        return;
      case 'refused':
        if (change.value === undefined) throw new Error(`the module state store refused a removal: ${JSON.stringify(answer)}`);
        throw new StateRefusal(refusalText(at, answer, limits));
      case 'changed':
        throw new Error(`the module state store answered "changed" to a write that named no expected text`);
      default:
        return answer satisfies never;
    }
  };

  /** One conditional write: true or false when it decided, the current text when the store answered `changed`. */
  const swapOnce = async (at: StateAt, swap: { key: string; value: string; expected: string | undefined }): Promise<boolean | { current: string | undefined }> => {
    const answer = await write(at, { key: swap.key, value: swap.value, only: { expected: swap.expected } });
    switch (answer.kind) {
      case 'written':
        return true;
      case 'refused':
        throw new StateRefusal(refusalText(at, answer, limits));
      case 'changed':
        return { current: answer.current };
      default:
        return answer satisfies never;
    }
  };

  return {
    async get(at, key) {
      checkPlace(at);
      refuseIf(keyRefusal(key));
      return store.get(at, key);
    },

    async entries(at, prefix, after) {
      checkPlace(at);
      refuseIf(prefixRefusal(prefix));
      refuseIf(cursorRefusal(after));
      if (after !== undefined && !isCursor(after)) throw new StateRefusal(notACursor(after));
      // No key holds such text, and the store could not be asked about it.
      if (unstorable(prefix)) return { entries: [], next: undefined };
      const page = await store.entries(at, prefix, after);
      const entries = page.entries.filter((entry) => entry.key.startsWith(prefix)).map(({ key, value }) => ({ key, value }));
      const bytes = entries.reduce((total, entry) => total + entryBytes(entry.key, entry.value), 0);
      if (entries.length > 1 && bytes > PAGE_BYTES) {
        throw new Error(`the module state store answered a page of ${entries.length} entries and ${bytes} bytes; a page holds at most ${PAGE_BYTES} bytes unless its one entry is larger`);
      }
      return { entries, next: page.next };
    },

    async set(at, key, value) {
      checkPlace(at);
      refuseIf(keyRefusal(key));
      checkValue(key, value);
      await plainWrite(at, { key, value });
    },

    async delete(at, key) {
      checkPlace(at);
      refuseIf(keyRefusal(key));
      await plainWrite(at, { key, value: undefined });
    },

    async compareAndSet(at, swap) {
      checkPlace(at);
      refuseIf(keyRefusal(swap.key));
      refuseIf(expectedRefusal(swap.key, swap.expected));
      checkValue(swap.key, swap.value);
      // No key holds such text, and the store could not be asked about it.
      if (swap.expected !== undefined && unstorable(swap.expected)) return false;
      // listen-fire parses the expected text as it parses a value, and an
      // expected value its parser refuses (`1e400`) matches nothing.
      if (swap.expected !== undefined && (scanJson(swap.expected) !== undefined || !parsesAsJson(swap.expected))) return false;
      const first = await swapOnce(at, swap);
      if (typeof first === 'boolean') return first;
      // The store compares text; a module's expected value is compared as JSON,
      // so the same value spelled otherwise is written once more, under the
      // spelling the store holds. A second respelling between is a loss.
      if (first.current === undefined || swap.expected === undefined || !sameJsonText(first.current, swap.expected)) return false;
      const second = await swapOnce(at, { ...swap, expected: first.current });
      return second === true;
    },

    async deleteState({ tenant, stateId }) {
      checkName('tenant', tenant);
      checkName('id', stateId);
      return writeNow((ended) => store.deleteState({ tenant, stateId, ended }));
    },

    async deleteModuleState({ tenant, module }) {
      checkName('tenant', tenant);
      checkName('module', module);
      return writeNow((ended) => store.deleteModule({ tenant, module, ended }));
    },
  };
}
