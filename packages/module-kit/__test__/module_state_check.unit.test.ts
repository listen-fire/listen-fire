// The check an embedder runs against their own store: the kit's memory store
// passes it, and each way a store can be wrong that the paper attack on the
// design named is caught by the case that drives it.

import { checkModuleStateStore, STORE_CHECK_CASES } from '../module_state_check';
import { isCursor, memoryModuleState, notACursor, PAGE_BYTES, StateRefusal, utf8Bytes } from '../module_state';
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
  | 'expected compared as JSON';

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

  const write = async (at: StateAt, change: StateWrite): Promise<WriteAnswer> => {
    const id = idOf(at);
    const found = states.get(id) ?? { at, keys: 0, bytes: 0, next: 1, entries: new Map() };
    if (fault === 'a refused first write keeps its state') states.set(id, found);
    const held = found.entries.get(change.key)?.value;
    if (fault === 'no lock between read and write') await turn();
    if (change.only !== undefined && !same(held, change.only.expected)) return { kind: 'changed', current: held };
    if (change.value === undefined) {
      if (held !== undefined) {
        found.entries.delete(change.key);
        found.keys -= 1;
        found.bytes -= size(change.key, held);
      }
      return { kind: 'written' };
    }
    const keys = found.keys + (held === undefined ? 1 : 0);
    const bytes = found.bytes - (held === undefined ? 0 : size(change.key, held)) + size(change.key, change.value);
    const grown = bytes - found.bytes;
    const stateChecked = fault !== 'a shrink passes the state limit' || grown > 0;
    if (stateChecked && (keys > change.limits.stateKeys || bytes > change.limits.stateBytes)) return { kind: 'refused', limit: 'state', keys, bytes };
    if (grown > 0) {
      const tenantBlind = fault === 'totals summed across tenants';
      const module = sum((other) => (tenantBlind || other.tenant === at.tenant) && other.module === at.module) + grown;
      if (module > change.limits.moduleBytes) return { kind: 'refused', limit: 'module', bytes: module };
      const tenant = sum((other) => tenantBlind || other.tenant === at.tenant) + grown;
      if (tenant > change.limits.tenantBytes) return { kind: 'refused', limit: 'tenant', bytes: tenant };
    }
    if (fault === 'no lock between read and write') await turn();
    const now = states.get(id) ?? found;
    states.set(id, now);
    if (held === undefined) now.entries.set(change.key, { value: change.value, place: now.next++ });
    else now.entries.set(change.key, { value: change.value, place: now.entries.get(change.key)?.place ?? now.next++ });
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
    async deleteState({ tenant, stateId }) {
      let keys = 0;
      for (const [id, state] of states) {
        if (state.at.tenant !== tenant || state.at.stateId !== stateId) continue;
        keys += state.entries.size;
        states.delete(id);
      }
      return { keys };
    },
    async deleteModule({ tenant, module }) {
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
  };
}

/** The cases whose findings name them. */
const failedCases = (found: string[]) => [...new Set(found.map((line) => STORE_CHECK_CASES.find((name) => line.startsWith(`${name}:`)) ?? line))];

describe('checkModuleStateStore', () => {
  it("passes the kit's memory store, two opens over one store standing in for two processes", async () => {
    const raw = memoryModuleState();
    expect(await checkModuleStateStore({ open: () => raw })).toEqual([]);
  });

  it('passes the faulty store with no fault, so each fault below is what fails it', async () => {
    const store = faultyStore(undefined);
    expect(await checkModuleStateStore({ open: () => store, rounds: 10 })).toEqual([]);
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
  ])('finds a store with %s', async (fault, cases) => {
    const store = faultyStore(fault);
    const found = await checkModuleStateStore({ open: () => store, rounds: 10 });
    for (const name of cases) expect(failedCases(found)).toContain(name);
  });
});
