// Deleting one state, or every state kept for a module, from the five store calls.

import { limitedModuleState, memoryModuleState, utf8Bytes } from '../module_state';
import type { ModuleStateStore, StateAt } from '../module_state';

const at = (stateId: string, module = 'A', tenant = 't1'): StateAt => ({ tenant, stateId, module });
const countsAt = (tenant = 't1'): StateAt => ({ tenant, stateId: '', module: '' });

async function allEntries(store: ModuleStateStore, where: StateAt, prefix = '') {
  const found: Array<{ key: string; value: string }> = [];
  for (let after: string | undefined; ; ) {
    const page = await store.entries(where, prefix, after);
    found.push(...page.entries);
    if (page.next === undefined) return found;
    after = page.next;
  }
}

const bytesOf = (found: Array<{ key: string; value: string }>) => found.reduce((sum, entry) => sum + utf8Bytes(entry.key) + utf8Bytes(entry.value), 0);

async function expectCountsEqualRecount(raw: ModuleStateStore, states: StateAt[], tenant = 't1') {
  let tenantBytes = 0;
  const perModule = new Map<string, number>();
  for (const where of states) {
    const found = await allEntries(raw, where);
    const text = await raw.get(countsAt(tenant), `state:${JSON.stringify([where.stateId, where.module])}`);
    expect(text === undefined ? { keys: 0, bytes: 0 } : JSON.parse(text)).toEqual({ keys: found.length, bytes: bytesOf(found) });
    perModule.set(where.module, (perModule.get(where.module) ?? 0) + bytesOf(found));
    tenantBytes += bytesOf(found);
  }
  for (const [module, bytes] of perModule) expect(Number((await raw.get(countsAt(tenant), `module:${module}`)) ?? 0)).toBe(bytes);
  expect(Number((await raw.get(countsAt(tenant), 'tenant')) ?? 0)).toBe(tenantBytes);
}

async function seeded() {
  const raw = memoryModuleState();
  const store = limitedModuleState(raw);
  await store.set(at('a'), 'k1', '"one"');
  await store.set(at('a'), 'k2', '2');
  await store.set(at('b'), 'k1', '"é"');
  await store.set(at('c'), 'x', '[1,2]');
  await store.set(at('a', 'B'), 'k1', '"other module"');
  await store.set(at('a', 'A', 't2'), 'k1', '"other tenant"');
  return { raw, store };
}

describe('deleteModuleState', () => {
  it('deletes every state of one module in one tenant and nothing else', async () => {
    const { raw, store } = await seeded();
    const beforeB = await allEntries(raw, at('a', 'B'));
    const beforeT2 = await allEntries(raw, at('a', 'A', 't2'));
    expect(await store.deleteModuleState({ tenant: 't1', module: 'A' })).toEqual({ keys: 4, states: 3 });
    for (const id of ['a', 'b', 'c']) expect(await allEntries(raw, at(id))).toEqual([]);
    expect(await allEntries(raw, at('a', 'B'))).toEqual(beforeB);
    expect(await allEntries(raw, at('a', 'A', 't2'))).toEqual(beforeT2);
    await expectCountsEqualRecount(raw, [at('a'), at('b'), at('c'), at('a', 'B')]);
    await expectCountsEqualRecount(raw, [at('a', 'A', 't2')], 't2');
    expect(await store.deleteModuleState({ tenant: 't1', module: 'A' })).toEqual({ keys: 0, states: 0 });
  });

  it('counts a state whose keys were all deleted earlier', async () => {
    const { raw, store } = await seeded();
    await store.delete(at('c'), 'x');
    expect(await store.deleteModuleState({ tenant: 't1', module: 'A' })).toEqual({ keys: 3, states: 3 });
    await expectCountsEqualRecount(raw, [at('a'), at('b'), at('c'), at('a', 'B')]);
  });

  it('finishes on a second call after the store failed part way', async () => {
    const raw = memoryModuleState();
    let deletes = 0;
    const flaky: ModuleStateStore = {
      get: (where, key) => raw.get(where, key),
      set: (where, key, value) => raw.set(where, key, value),
      entries: (where, prefix, after) => raw.entries(where, prefix, after),
      compareAndSet: (where, swap) => raw.compareAndSet(where, swap),
      delete: async (where, key) => {
        deletes += 1;
        if (deletes === 3) throw new Error('store went away');
        return raw.delete(where, key);
      },
    };
    const store = limitedModuleState(flaky);
    await store.set(at('a'), 'k1', '"one"');
    await store.set(at('a'), 'k2', '2');
    await store.set(at('b'), 'k1', '"two"');
    await store.set(at('a', 'B'), 'k1', '"kept"');
    await expect(store.deleteModuleState({ tenant: 't1', module: 'A' })).rejects.toThrow('store went away');
    await store.deleteModuleState({ tenant: 't1', module: 'A' });
    expect(await allEntries(raw, at('a'))).toEqual([]);
    expect(await allEntries(raw, at('b'))).toEqual([]);
    await expectCountsEqualRecount(raw, [at('a'), at('b'), at('a', 'B')]);
  });
});

describe('deleteState', () => {
  it('answers 0 and writes nothing for an id with nothing under it', async () => {
    const { raw, store } = await seeded();
    const keysBefore = (await allEntries(raw, countsAt())).map((entry) => entry.key);
    const valuesBefore = await allEntries(raw, countsAt());
    expect(await store.deleteState(at('nothing'))).toEqual({ keys: 0 });
    expect((await allEntries(raw, countsAt())).map((entry) => entry.key)).toEqual(keysBefore);
    expect(await allEntries(raw, countsAt())).toEqual(valuesBefore);
  });

  it('deletes one state and leaves the others', async () => {
    const { raw, store } = await seeded();
    expect(await store.deleteState(at('a'))).toEqual({ keys: 2 });
    expect(await allEntries(raw, at('b'))).toHaveLength(1);
    await expectCountsEqualRecount(raw, [at('a'), at('b'), at('c'), at('a', 'B')]);
  });

  it('queues behind a write of the same state', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState(raw);
    await store.set(at('a'), 'k1', '"one"');
    await Promise.all([store.set(at('a'), 'k2', '"two"'), store.deleteState(at('a')), store.set(at('a'), 'k3', '"three"')]);
    await expectCountsEqualRecount(raw, [at('a')]);
    expect((await allEntries(raw, at('a'))).map((entry) => entry.key)).toEqual(['k3']);
  });
});

describe('deleteState when the store fails while the counts come down', () => {
  async function neverBelow(raw: ModuleStateStore, states: StateAt[]) {
    let tenantBytes = 0;
    const perModule = new Map<string, number>();
    for (const where of states) {
      const found = await allEntries(raw, where);
      const text = await raw.get(countsAt(), `state:${JSON.stringify([where.stateId, where.module])}`);
      const held = text === undefined ? { keys: 0, bytes: 0 } : JSON.parse(text);
      expect(held.keys).toBeGreaterThanOrEqual(found.length);
      expect(held.bytes).toBeGreaterThanOrEqual(bytesOf(found));
      perModule.set(where.module, (perModule.get(where.module) ?? 0) + bytesOf(found));
      tenantBytes += bytesOf(found);
    }
    for (const [module, bytes] of perModule) expect(Number((await raw.get(countsAt(), `module:${module}`)) ?? 0)).toBeGreaterThanOrEqual(bytes);
    expect(Number((await raw.get(countsAt(), 'tenant')) ?? 0)).toBeGreaterThanOrEqual(tenantBytes);
  }

  const failing = (raw: ModuleStateStore, where: (call: string, key: string) => boolean): ModuleStateStore => ({
    get: (w, k) => raw.get(w, k),
    set: (w, k, v) => raw.set(w, k, v),
    entries: (w, p, a) => raw.entries(w, p, a),
    delete: async (w, k) => {
      if (where('delete', k)) throw new Error('delete failed');
      return raw.delete(w, k);
    },
    compareAndSet: async (w, swap) => {
      if (where('compareAndSet', swap.key)) throw new Error('compareAndSet failed');
      return raw.compareAndSet(w, swap);
    },
  });

  it.each([
    ['the delete of the state count key', 'delete', 'state:'],
    ['the lowering of the module count', 'compareAndSet', 'module:'],
    ['the lowering of the tenant count', 'compareAndSet', 'tenant'],
  ])('keeps every count at or above a recount when %s fails, and a repeat finishes', async (_label, call, keyStart) => {
    const raw = memoryModuleState();
    await limitedModuleState(raw).set(at('a'), 'k1', '"one"');
    await limitedModuleState(raw).set(at('b'), 'k1', '"two"');
    let armed = true;
    const store = limitedModuleState(failing(raw, (c, k) => armed && c === call && k.startsWith(keyStart)));
    await expect(store.deleteState(at('a'))).rejects.toThrow('failed');
    await neverBelow(raw, [at('a'), at('b')]);
    armed = false;
    await store.deleteState(at('a'));
    await neverBelow(raw, [at('a'), at('b')]);
  });
});
