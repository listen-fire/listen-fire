// Deleting a state id, or every state kept for a module: each is one store call.

import { limitedModuleState, memoryModuleState, notEnded, STATE_LIMITS } from '../module_state';
import type { ModuleStateStore, StateAt, StateLimits } from '../module_state';

const at = (stateId: string, module = 'A', tenant = 't1'): StateAt => ({ tenant, stateId, module });
const NO_ROOM: StateLimits = { stateKeys: 0, stateBytes: 0, moduleBytes: 0, tenantBytes: 0 };

async function allEntries(store: Pick<ModuleStateStore, 'entries'>, where: StateAt) {
  const found: Array<{ key: string; value: string }> = [];
  for (let after: string | undefined; ; ) {
    const page = await store.entries(where, '', after);
    found.push(...page.entries);
    if (page.next === undefined) return found;
    after = page.next;
  }
}

/** The module's and the tenant's totals, read by a write each refuses at exactly that total. */
async function totals(raw: ModuleStateStore, where: StateAt) {
  const module = await raw.write(where, { key: 'probe', value: '0', only: undefined, limits: { ...STATE_LIMITS, moduleBytes: 0 }, ended: notEnded });
  const tenant = await raw.write(where, { key: 'probe', value: '0', only: undefined, limits: { ...STATE_LIMITS, tenantBytes: 0 }, ended: notEnded });
  if (module.kind !== 'refused' || tenant.kind !== 'refused') throw new Error('the probes were written');
  return { module: module.bytes - 6, tenant: tenant.bytes - 6 };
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
    expect(await totals(raw, at('a'))).toEqual({ module: 0, tenant: 16 });
    expect(await store.deleteModuleState({ tenant: 't1', module: 'A' })).toEqual({ keys: 0, states: 0 });
  });

  it('counts a state whose keys were all deleted earlier', async () => {
    const { store } = await seeded();
    await store.delete(at('c'), 'x');
    expect(await store.deleteModuleState({ tenant: 't1', module: 'A' })).toEqual({ keys: 3, states: 3 });
  });
});

describe('deleteState', () => {
  it('answers 0 for an id with nothing under it', async () => {
    const { store } = await seeded();
    expect(await store.deleteState({ tenant: 't1', stateId: 'nothing' })).toEqual({ keys: 0 });
  });

  it('deletes the id in every module of the tenant, as Rust deletes a state id, and leaves the other ids and tenants', async () => {
    const { raw, store } = await seeded();
    expect(await store.deleteState({ tenant: 't1', stateId: 'a' })).toEqual({ keys: 3 });
    expect(await allEntries(raw, at('a'))).toEqual([]);
    expect(await allEntries(raw, at('a', 'B'))).toEqual([]);
    expect(await allEntries(raw, at('b'))).toHaveLength(1);
    expect(await allEntries(raw, at('a', 'A', 't2'))).toHaveLength(1);
    expect(await totals(raw, at('a'))).toEqual({ module: 12, tenant: 12 });
  });

  it('is one store call, so a write started with it lands wholly before or wholly after it', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState(raw);
    await store.set(at('a'), 'k1', '"one"');
    await Promise.all([store.set(at('a'), 'k2', '"two"'), store.deleteState({ tenant: 't1', stateId: 'a' }), store.set(at('a'), 'k3', '"three"')]);
    const held = (await allEntries(raw, at('a'))).map((entry) => entry.key);
    const answer = await raw.write(at('a'), { key: 'probe', value: '0', only: undefined, limits: NO_ROOM, ended: notEnded });
    expect(answer).toMatchObject({ kind: 'refused', limit: 'state', keys: held.length + 1 });
  });
});
