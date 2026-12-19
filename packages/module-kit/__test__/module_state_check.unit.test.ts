// The check an embedder runs against their own store: the kit's memory store
// passes it, and each way a store can be wrong that the paper attack on the
// design named is caught by the case that drives it.

import { checkModuleStateStore, STORE_CHECK_CASES, UNBOUNDED_CALLS } from '../module_state_check';
import { CALL_ENDED, isCursor, memoryModuleState, notACursor, PAGE_BYTES, StateRefusal, utf8Bytes } from '../module_state';
import type { ModuleStateStore, StateAt, StateEntry, StateWrite, WriteAnswer } from '../module_state';

type Fault =
  | 'no lock between read and write'
  | 'sizes in UTF-16 units'
  | 'prefix as a LIKE pattern'
  | 'cursor as an offset'
  | 'cursor read by Number()'
  | 'totals summed across tenants'
  | 'a refused first write keeps its state'
  | 'a shrink passes the state limit'
  | 'expected compared as JSON'
  | 'a conditional write is held to no limit'
  | 'totals checked for a new key only'
  | "sums leave out the state's own bytes"
  | 'a removal omits the tenant'
  | 'the module sum spans every tenant'
  | 'the key read inside a write omits the tenant'
  | 'a write whose call has ended is made'
  | 'deleteModule throws'
  | 'calls are not bounded';

/** A store written as an embedder might, with one fault. */
function faultyStore(fault: Fault | undefined): ModuleStateStore {
  interface State {
    at: StateAt;
    keys: number;
    bytes: number;
    next: number;
    entries: Map<string, { value: string; place: number }>;
  }
  const states = new Map<string, State>();
  const idOf = (at: StateAt) => JSON.stringify([at.tenant, at.stateId, at.module]);
  const size = (key: string, value: string) => (fault === 'sizes in UTF-16 units' ? key.length + value.length : utf8Bytes(key) + utf8Bytes(value));
  const sum = (holds: (at: StateAt) => boolean) => [...states.values()].filter((state) => holds(state.at)).reduce((total, state) => total + state.bytes, 0);
  const turn = () => new Promise<void>((resolve) => setImmediate(resolve));
  const prefixMatches = (key: string, prefix: string) => {
    if (fault !== 'prefix as a LIKE pattern') return key.startsWith(prefix);
    const pattern = prefix.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/%/g, '.*').replace(/_/g, '.');
    return new RegExp(`^${pattern}`).test(key);
  };
  const same = (held: string | undefined, expected: string | undefined) => {
    if (fault !== 'expected compared as JSON' || held === undefined || expected === undefined) return held === expected;
    return JSON.stringify(JSON.parse(held)) === JSON.stringify(JSON.parse(expected));
  };

  const refuseEnded = (ended: () => boolean) => {
    if (fault !== 'a write whose call has ended is made' && ended()) throw new StateRefusal(CALL_ENDED);
  };
  /** Where a key's text is read from: its own state, or, with that fault, the first state of any tenant with its id and module that holds it. */
  const heldText = (at: StateAt, found: State, key: string) => {
    if (fault !== 'the key read inside a write omits the tenant') return found.entries.get(key)?.value;
    for (const state of states.values()) {
      if (state.at.stateId === at.stateId && state.at.module === at.module && state.entries.has(key)) return state.entries.get(key)?.value;
    }
    return undefined;
  };

  const write = async (at: StateAt, change: StateWrite): Promise<WriteAnswer> => {
    refuseEnded(change.ended);
    const id = idOf(at);
    const found = states.get(id) ?? { at, keys: 0, bytes: 0, next: 1, entries: new Map() };
    if (fault === 'a refused first write keeps its state') states.set(id, found);
    const held = heldText(at, found, change.key);
    if (fault === 'no lock between read and write') await turn();
    if (change.only !== undefined && !same(held, change.only.expected)) return { kind: 'changed', current: held };
    if (change.value === undefined) {
      if (held !== undefined) {
        found.entries.delete(change.key);
        found.keys -= 1;
        found.bytes -= size(change.key, held);
        if (fault === 'a removal omits the tenant') {
          for (const other of states.values()) if (other.at.stateId === at.stateId && other.at.module === at.module) other.entries.delete(change.key);
        }
      }
      return { kind: 'written' };
    }
    const keys = found.keys + (held === undefined ? 1 : 0);
    const bytes = found.bytes - (held === undefined ? 0 : size(change.key, held)) + size(change.key, change.value);
    const grown = bytes - found.bytes;
    const unlimited = fault === 'a conditional write is held to no limit' && change.only !== undefined;
    const stateChecked = !unlimited && (fault !== 'a shrink passes the state limit' || grown > 0);
    if (stateChecked && (keys > change.limits.stateKeys || bytes > change.limits.stateBytes)) return { kind: 'refused', limit: 'state', keys, bytes };
    const totalsChecked = !unlimited && grown > 0 && (fault !== 'totals checked for a new key only' || held === undefined);
    if (totalsChecked) {
      const tenantBlind = fault === 'totals summed across tenants';
      const others = (other: StateAt) => fault !== "sums leave out the state's own bytes" || idOf(other) !== id;
      const module = sum((other) => (tenantBlind || fault === 'the module sum spans every tenant' || other.tenant === at.tenant) && other.module === at.module && others(other)) + grown;
      if (module > change.limits.moduleBytes) return { kind: 'refused', limit: 'module', bytes: module };
      const tenant = sum((other) => (tenantBlind || other.tenant === at.tenant) && others(other)) + grown;
      if (tenant > change.limits.tenantBytes) return { kind: 'refused', limit: 'tenant', bytes: tenant };
    }
    if (fault === 'no lock between read and write') await turn();
    const now = states.get(id) ?? found;
    states.set(id, now);
    const place = now.entries.get(change.key)?.place;
    now.entries.set(change.key, { value: change.value, place: place ?? now.next++ });
    now.keys = keys;
    now.bytes = bytes;
    return { kind: 'written' };
  };

  return {
    async get(at, key) {
      return states.get(idOf(at))?.entries.get(key)?.value;
    },
    async entries(at, prefix, after) {
      const loose = fault === 'cursor read by Number()';
      if (after !== undefined && !(loose ? Number.isFinite(Number(after)) && after !== '' : isCursor(after))) throw new StateRefusal(notACursor(after));
      const all = [...(states.get(idOf(at))?.entries ?? [])].filter(([key]) => prefixMatches(key, prefix)).sort(([, a], [, b]) => a.place - b.place);
      const byOffset = fault === 'cursor as an offset';
      const from = after === undefined ? 0 : Number(after);
      const rest = byOffset ? all.slice(from) : all.filter(([, held]) => held.place > from);
      const page: StateEntry[] = [];
      let bytes = 0;
      for (const [key, held] of rest) {
        const entry = size(key, held.value);
        if (page.length > 0 && bytes + entry > PAGE_BYTES) {
          const last = all.findIndex(([other]) => other === page[page.length - 1].key);
          return { entries: page, next: String(byOffset ? last + 1 : (all[last]?.[1].place ?? 0)) };
        }
        page.push({ key, value: held.value });
        bytes += entry;
      }
      return { entries: page, next: undefined };
    },
    write,
    async deleteState({ tenant, stateId, ended }) {
      refuseEnded(ended);
      let keys = 0;
      for (const [id, state] of states) {
        if (state.at.tenant !== tenant || state.at.stateId !== stateId) continue;
        keys += state.entries.size;
        states.delete(id);
      }
      return { keys };
    },
    async deleteModule({ tenant, module, ended }) {
      refuseEnded(ended);
      if (fault === 'deleteModule throws') throw new Error('the database is gone');
      let keys = 0;
      let removed = 0;
      for (const [id, state] of states) {
        if (state.at.tenant !== tenant || state.at.module !== module) continue;
        keys += state.entries.size;
        removed += 1;
        states.delete(id);
      }
      return { keys, states: removed };
    },
    ...(fault === 'calls are not bounded' ? { boundsCalls: async () => false } : { boundsCalls: async () => true }),
  };
}

/** The cases whose findings name them. */
const failedCases = (found: string[]) => [...new Set(found.map((line) => STORE_CHECK_CASES.find((name) => line.startsWith(`${name}:`)) ?? line))];

describe('checkModuleStateStore', () => {
  it("passes the kit's memory store, two opens over one store standing in for two processes", async () => {
    const raw = memoryModuleState();
    expect((await checkModuleStateStore({ open: () => raw })).found).toEqual([]);
  });

  it('says what it did not check: a store with no boundsCalls, and not one that answers it', async () => {
    const raw = memoryModuleState();
    expect((await checkModuleStateStore({ open: () => raw, rounds: 2 })).notChecked).toEqual([expect.stringContaining('was not checked')]);
    const store = faultyStore(undefined);
    expect((await checkModuleStateStore({ open: () => store, rounds: 2 })).notChecked).toEqual([]);
  });

  it('passes the faulty store with no fault, so each fault below is what fails it', async () => {
    const store = faultyStore(undefined);
    expect((await checkModuleStateStore({ open: () => store, rounds: 10 })).found).toEqual([]);
  });

  it.each<[Fault, string[]]>([
    ['no lock between read and write', ['distinct first keys written at once from two stores pass a key limit not once', 'two stores at once: first writes of one key, removals of one key, a write racing a delete of its state']],
    ['sizes in UTF-16 units', ['sizes are UTF-8 bytes, at the limit and one past']],
    ['prefix as a LIKE pattern', ['a prefix is text, not a pattern']],
    ['cursor as an offset', ['a listing by one store while the other removes keys neither skips nor repeats a key that stays']],
    ['cursor read by Number()', ['a cursor is what Rust reads as an i64, and anything else is refused as not one']],
    ['totals summed across tenants', ["a module's bytes are summed across its states, a tenant's across its modules, in that tenant only", 'equal state ids and modules in two tenants stay apart']],
    ['a refused first write keeps its state', ['a refused write changes nothing']],
    ['a shrink passes the state limit', ['a state already past its limit refuses a shrinking replacement; only the totals let a shrink through']],
    ['expected compared as JSON', ['a conditional write compares exact text']],
    ['a conditional write is held to no limit', ['a conditional write is held to every limit a plain write is']],
    ['totals checked for a new key only', ['a replacement that grows is held to the module and tenant totals']],
    ["sums leave out the state's own bytes", ["a state's own bytes count toward the totals it is written under"]],
    ['a removal omits the tenant', ['equal state ids and modules in two tenants stay apart']],
    ['the module sum spans every tenant', ["a module's bytes are summed across its states, a tenant's across its modules, in that tenant only"]],
    ['the key read inside a write omits the tenant', ['equal state ids and modules in two tenants stay apart']],
    ['a write whose call has ended is made', ['a write or delete whose call has ended is not made']],
    ['calls are not bounded', ['every call is bounded by the database']],
  ])('finds a store with %s', async (fault, cases) => {
    const store = faultyStore(fault);
    const { found } = await checkModuleStateStore({ open: () => store, rounds: 10 });
    for (const name of cases) expect(failedCases(found)).toContain(name);
  });

  it("names the property of a store whose database lets a call run for ever, in the check's fixed words", async () => {
    const store = faultyStore('calls are not bounded');
    const { found } = await checkModuleStateStore({ open: () => store, rounds: 2 });
    expect(found).toEqual([`every call is bounded by the database: ${UNBOUNDED_CALLS}`]);
  });

  it('reports a cleanup that failed, by tenant and module, rather than leaving what it wrote without a word', async () => {
    const store = faultyStore('deleteModule throws');
    const { found } = await checkModuleStateStore({ open: () => store, rounds: 2 });
    expect(found.filter((line) => line.startsWith('cleanup: '))).toHaveLength(STORE_CHECK_CASES.length * 2 * 2);
    expect(found).toContainEqual(expect.stringMatching(/^cleanup: deleting what the check wrote for @lf-check\/one in tenant lf-check-.* threw Error: the database is gone$/));
  });
});
