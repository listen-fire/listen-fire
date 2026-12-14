// The kit's memory store and the limits `limitedModuleState` puts on any store.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { limitedModuleState, memoryModuleState, utf8Bytes, STATE_LIMITS } from '../module_state';
import type { ModuleStateStore, StateAt, StateLimits } from '../module_state';

const at = (stateId: string, module = '@lf/keeper', tenant = 't1'): StateAt => ({ tenant, stateId, module });
const countsAt = (tenant = 't1'): StateAt => ({ tenant, stateId: '', module: '' });
const lowered = (change: Partial<StateLimits>): StateLimits => ({ ...STATE_LIMITS, ...change });

async function allEntries(store: ModuleStateStore, where: StateAt, prefix = '') {
  const found: Array<{ key: string; value: string }> = [];
  for (let after: string | undefined; ; ) {
    const page = await store.entries(where, prefix, after);
    found.push(...page.entries);
    if (page.next === undefined) return found;
    after = page.next;
  }
}

async function recount(store: ModuleStateStore, where: StateAt) {
  const found = await allEntries(store, where);
  return { keys: found.length, bytes: found.reduce((sum, entry) => sum + utf8Bytes(entry.key) + utf8Bytes(entry.value), 0) };
}

async function counted(raw: ModuleStateStore, where: StateAt) {
  const text = await raw.get(countsAt(where.tenant), `state:${JSON.stringify([where.stateId, where.module])}`);
  return text === undefined ? { keys: 0, bytes: 0 } : JSON.parse(text);
}

describe('the kit memory store, through the wrapper', () => {
  it('keeps tenants apart and a delete names its tenant', async () => {
    const store = limitedModuleState(memoryModuleState());
    await store.set(at('a'), 'k', '1');
    expect(await store.get(at('a'), 'k')).toBe('1');
    expect(await store.get(at('a', '@lf/keeper', 't2'), 'k')).toBeUndefined();
    await store.delete(at('a', '@lf/keeper', 't2'), 'k');
    expect(await store.get(at('a'), 'k')).toBe('1');
  });

  it('answers keys in the order first written', async () => {
    const store = limitedModuleState(memoryModuleState());
    for (const key of ['p/1', 'q/1', 'p/2']) await store.set(at('a'), key, '1');
    await store.set(at('a'), 'p/1', '2');
    expect((await allEntries(store, at('a'), 'p/')).map((entry) => entry.key)).toEqual(['p/1', 'p/2']);
    await store.delete(at('a'), 'p/2');
    await store.set(at('a'), 'p/2', '1');
    expect((await allEntries(store, at('a'), 'p/')).map((entry) => entry.key)).toEqual(['p/1', 'p/2']);
    await store.delete(at('a'), 'p/1');
    await store.set(at('a'), 'p/1', '1');
    expect((await allEntries(store, at('a'), 'p/')).map((entry) => entry.key)).toEqual(['p/2', 'p/1']);
  });

  it('matches a prefix as text, not as a pattern', async () => {
    const store = limitedModuleState(memoryModuleState());
    for (const key of ['a%b', 'a_b', 'aXb', 'a\\b', 'é/1', 'e/1']) await store.set(at('a'), key, '1');
    expect((await allEntries(store, at('a'), 'a%')).map((entry) => entry.key)).toEqual(['a%b']);
    expect((await allEntries(store, at('a'), 'é/')).map((entry) => entry.key)).toEqual(['é/1']);
  });

  it('pages by bytes and `next` resumes', async () => {
    const store = limitedModuleState(memoryModuleState());
    const big = JSON.stringify('x'.repeat(300_000));
    for (const key of ['1', '2', '3', '4', '5']) await store.set(at('a'), key, big);
    const first = await store.entries(at('a'), '', undefined);
    expect(first.entries.map((entry) => entry.key)).toEqual(['1', '2', '3']);
    expect(first.next).toBeDefined();
    const second = await store.entries(at('a'), '', first.next);
    expect(second.entries.map((entry) => entry.key)).toEqual(['4', '5']);
    expect(second.next).toBeUndefined();
  });

  it('answers a first entry larger than a page', async () => {
    const raw = memoryModuleState();
    await raw.set(at('a'), 'big', JSON.stringify('x'.repeat(1_100_000)));
    await raw.set(at('a'), 'small', '1');
    const first = await raw.entries(at('a'), '', undefined);
    expect(first.entries.map((entry) => entry.key)).toEqual(['big']);
    expect((await raw.entries(at('a'), '', first.next)).entries.map((entry) => entry.key)).toEqual(['small']);
  });
});

describe('compareAndSet over the shared cases', () => {
  interface Case {
    stored?: unknown;
    expected?: unknown;
    same: boolean;
  }
  const cases: Case[] = JSON.parse(readFileSync(join(__dirname, 'fixtures', 'kv_compare_cases.json'), 'utf8'));
  const text = (value: unknown): string | undefined => (value === undefined ? undefined : JSON.stringify(value));

  it.each(cases.map((c) => [JSON.stringify(c), c] as const))('%s', async (_label, c) => {
    const store = limitedModuleState(memoryModuleState());
    const stored = text(c.stored);
    if (stored !== undefined) await store.set(at('a'), 'k', stored);
    expect(await store.compareAndSet(at('a'), { key: 'k', expected: text(c.expected), value: '"new"' })).toBe(c.same);
    expect(await store.get(at('a'), 'k')).toBe(c.same ? '"new"' : stored);
  });
});

describe('the value checks', () => {
  it('refuses text that is not JSON, and nesting past 128', async () => {
    const store = limitedModuleState(memoryModuleState());
    await expect(store.set(at('a'), 'v', '{')).rejects.toThrow('the value of "v" is not JSON');
    await expect(store.set(at('a'), 'deep', '['.repeat(129) + ']'.repeat(129))).rejects.toThrow(
      'the value of "deep" is nested more than 128 levels deep; a module state value may nest at most 128',
    );
    await expect(store.compareAndSet(at('a'), { key: 'deep', expected: undefined, value: '['.repeat(129) + ']'.repeat(129) })).rejects.toThrow('nested more than 128');
    await store.set(at('a'), 'ok', '['.repeat(128) + ']'.repeat(128));
    await store.set(at('a'), 'brackets-in-a-string', JSON.stringify('['.repeat(300)));
  });
});

describe('the totals', () => {
  it('refuses a state past its keys, and past its bytes, with the exact text', async () => {
    const keys = limitedModuleState(memoryModuleState(), lowered({ stateKeys: 2 }));
    await keys.set(at('a'), 'a', '1');
    await keys.set(at('a'), 'b', '1');
    await expect(keys.set(at('a'), 'c', '1')).rejects.toThrow(
      "this credential's state for @lf/keeper would hold 3 keys and 6 bytes; one state may hold 2 keys and 16777216 bytes",
    );
    await keys.set(at('a'), 'b', '2');
    const bytes = limitedModuleState(memoryModuleState(), lowered({ stateBytes: 10 }));
    await bytes.set(at('a'), 'k', '"12345"');
    await expect(bytes.set(at('a'), 'j', '"1234"')).rejects.toThrow(
      "this credential's state for @lf/keeper would hold 2 keys and 15 bytes; one state may hold 10000 keys and 10 bytes",
    );
  });

  it('refuses a module past its share across two state ids', async () => {
    const store = limitedModuleState(memoryModuleState(), lowered({ moduleBytes: 10 }));
    await store.set(at('a'), 'k', '"12345"');
    await expect(store.set(at('b'), 'k', '"12345"')).rejects.toThrow(
      '@lf/keeper would hold 16 bytes of this tenant\'s module state; one module may hold 10',
    );
    await store.set(at('b', '@lf/other'), 'k', '"12345"');
  });

  it('refuses a tenant past its total across two modules', async () => {
    const store = limitedModuleState(memoryModuleState(), lowered({ tenantBytes: 10 }));
    await store.set(at('a'), 'k', '"12345"');
    await expect(store.set(at('a', '@lf/other'), 'k', '"12345"')).rejects.toThrow("this tenant's module state would hold 16 bytes; it may hold 10");
    await store.set(at('a', '@lf/other', 't2'), 'k', '"12345"');
  });

  it('counts a refused write back out', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState(raw, lowered({ moduleBytes: 10 }));
    await store.set(at('a'), 'k', '"12345"');
    await expect(store.set(at('b'), 'k', '"12345"')).rejects.toThrow('would hold');
    expect(await counted(raw, at('b'))).toEqual({ keys: 0, bytes: 0 });
    expect(await counted(raw, at('a'))).toEqual(await recount(raw, at('a')));
  });
});

describe('the counts equal a recount, in UTF-8 bytes', () => {
  async function moduleAndTenantBytes(raw: ModuleStateStore) {
    return [Number(await raw.get(countsAt(), 'module:@lf/keeper')), Number(await raw.get(countsAt(), 'tenant'))];
  }

  it('after each kind of write', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState(raw, lowered({ stateKeys: 3 }));
    const check = async () => {
      expect(await counted(raw, at('a'))).toEqual(await recount(raw, at('a')));
      const { bytes } = await recount(raw, at('a'));
      expect(await moduleAndTenantBytes(raw)).toEqual([bytes, bytes]);
    };
    await store.set(at('a'), 'é', '"abc"');
    await check();
    await store.set(at('a'), 'é', '"abcdefgh"');
    await check();
    await store.set(at('a'), 'é', '"abcdefgh"');
    await check();
    await store.set(at('a'), 'é', '"a"');
    await check();
    await store.delete(at('a'), 'missing');
    await check();
    expect(await store.compareAndSet(at('a'), { key: 'é', expected: '"nope"', value: '"x"' })).toBe(false);
    await check();
    expect(await store.compareAndSet(at('a'), { key: 'é', expected: '"a"', value: '"xyz"' })).toBe(true);
    await check();
    await store.set(at('a'), 'b', '1');
    await store.set(at('a'), 'c', '1');
    await expect(store.set(at('a'), 'd', '1')).rejects.toThrow('would hold');
    await check();
    await store.delete(at('a'), 'b');
    await check();
  });

  it('after a set the store throws on', async () => {
    const raw = memoryModuleState();
    let thrown = false;
    const flaky: ModuleStateStore = {
      ...raw,
      set: async (where, key, value) => {
        if (!thrown) {
          thrown = true;
          throw new Error('disk full');
        }
        return raw.set(where, key, value);
      },
      get: (where, key) => raw.get(where, key),
      delete: (where, key) => raw.delete(where, key),
      entries: (where, prefix, after) => raw.entries(where, prefix, after),
      compareAndSet: (where, swap) => raw.compareAndSet(where, swap),
    };
    const store = limitedModuleState(flaky);
    await expect(store.set(at('a'), 'k', '"v"')).rejects.toThrow('disk full');
    expect(await counted(raw, at('a'))).toEqual({ keys: 0, bytes: 0 });
    await store.set(at('a'), 'k', '"v"');
    expect(await counted(raw, at('a'))).toEqual(await recount(raw, at('a')));
  });

  it('with writes started together', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState(raw);
    await Promise.all(Array.from({ length: 20 }, (_unused, index) => store.set(at('a'), `k${index % 7}`, JSON.stringify('x'.repeat(index)))));
    expect(await counted(raw, at('a'))).toEqual(await recount(raw, at('a')));
  });

  it('shares one queue between two wrappers of one store', async () => {
    const raw = memoryModuleState();
    const one = limitedModuleState(raw);
    const two = limitedModuleState(raw);
    await Promise.all(Array.from({ length: 20 }, (_unused, index) => (index % 2 ? one : two).set(at('a'), `k${index % 5}`, JSON.stringify('y'.repeat(index)))));
    expect(await counted(raw, at('a'))).toEqual(await recount(raw, at('a')));
  });
});
