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

describe('what both hosts read the same', () => {
  it('refuses a number that is not finite, and a lone surrogate, as not JSON', async () => {
    const store = limitedModuleState(memoryModuleState());
    for (const text of ['1e999', '[1e999]', '{"a":-1e999}', '"\\ud800"', '"\\udc00"', '{"\\ud800":1}', '["\\ud83d"]', '"\ud800"']) {
      await expect(store.set(at('a'), 'v', text)).rejects.toThrow('the value of "v" is not JSON');
    }
    for (const text of ['1e-999', '"\\ud83d\\ude00"', '1.7976931348623157e308', '"\u00e9"']) await store.set(at('a'), 'v', text);
  });

  it('reads the text, so a duplicate key cannot hide what the first member held', async () => {
    const store = limitedModuleState(memoryModuleState());
    const refused = [
      '{"a":1e999,"a":1}',
      '{"a":"\\ud800","a":1}',
      '{"a":{"b":[{"c":[-1E+999]}]}}',
      '{"x":{"\\udfff":1}}',
      '["\\ud83d\\u0041"]',
      '"\\ud83d\\ud83d"',
    ];
    for (const text of refused) await expect(store.set(at('a'), 'v', text)).rejects.toThrow('the value of "v" is not JSON');
    const accepted = ['"\\\\ud800"', '{"\\\\ud800":1}', '"\\ud83d\\ude00"', '{"\\ud83d\\ude00":"\\uD83D\\uDE00"}', '1e308', '-0', '12345678901234567890123456789', '[0.5e-3,-2E+2]'];
    for (const text of accepted) await store.set(at('a'), 'v', text);
  });

  it('reads a list cursor as Rust reads an i64: a sign, decimal digits, in range', async () => {
    const raw = memoryModuleState();
    await raw.set(at('a'), 'k', '1');
    for (const after of ['', '0x10', '1e1', '1.5', ' 1', '+', '-', '9223372036854775808', '-9223372036854775809']) {
      await expect(raw.entries(at('a'), '', after)).rejects.toThrow(`"${after}" is not a cursor this module state gave`);
    }
    for (const after of ['0', '+0', '-5', '-9223372036854775808']) expect((await raw.entries(at('a'), '', after)).entries).toHaveLength(1);
    for (const after of ['+5', '9223372036854775807']) expect((await raw.entries(at('a'), '', after)).entries).toHaveLength(0);
  });

  it('refuses the place the counts live in, as a host mistake', async () => {
    const store = limitedModuleState(memoryModuleState());
    await expect(store.set(at('', ''), 'tenant', '1')).rejects.toThrow('the counts');
    await expect(store.deleteState(at('', ''))).rejects.toThrow('the counts');
    await store.set(at('', 'M'), 'tenant', '1');
    await store.set(at('s', ''), 'tenant', '1');
  });

  it('gives up on a count the store never accepts', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState({ ...raw, get: (w, k) => raw.get(w, k), set: (w, k, v) => raw.set(w, k, v), delete: (w, k) => raw.delete(w, k), entries: (w, p, a) => raw.entries(w, p, a), compareAndSet: async () => false });
    await expect(store.set(at('a'), 'k', '1')).rejects.toThrow('never accepted');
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

  it('names the narrowest limit a write passes, as Rust does', async () => {
    const store = limitedModuleState(memoryModuleState(), lowered({ stateKeys: 1, moduleBytes: 10, tenantBytes: 10 }));
    await store.set(at('a'), 'k', '"12345"');
    await expect(store.set(at('a'), 'j', '"12345"')).rejects.toThrow("this credential's state for @lf/keeper would hold 2 keys and 16 bytes");
    await expect(store.set(at('b'), 'j', '"12345"')).rejects.toThrow("@lf/keeper would hold 16 bytes of this tenant's module state; one module may hold 10");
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

async function moduleAndTenantBytes(raw: ModuleStateStore) {
  return [Number((await raw.get(countsAt(), 'module:@lf/keeper')) ?? 0), Number((await raw.get(countsAt(), 'tenant')) ?? 0)];
}

async function check(raw: ModuleStateStore) {
  expect(await counted(raw, at('a'))).toEqual(await recount(raw, at('a')));
  const { bytes } = await recount(raw, at('a'));
  expect(await moduleAndTenantBytes(raw)).toEqual([bytes, bytes]);
}

/** A count above a recount only refuses writes early; one below lets a limit be passed. */
async function checkNeverBelow(raw: ModuleStateStore) {
  const truth = await recount(raw, at('a'));
  const state = await counted(raw, at('a'));
  expect(state.keys).toBeGreaterThanOrEqual(truth.keys);
  expect(state.bytes).toBeGreaterThanOrEqual(truth.bytes);
  for (const held of await moduleAndTenantBytes(raw)) expect(held).toBeGreaterThanOrEqual(truth.bytes);
}

/** A store whose calls throw where `fail` says: before the call reaches `raw`, or after it did. */
function failingStore(raw: ModuleStateStore, fail: (call: string, key: string) => 'before' | 'after' | undefined): ModuleStateStore {
  const through = async <T>(call: string, key: string, run: () => Promise<T>): Promise<T> => {
    const how = fail(call, key);
    if (how === 'before') throw new Error(`${call} failed before`);
    const answer = await run();
    if (how === 'after') throw new Error(`${call} failed after`);
    return answer;
  };
  return {
    get: (where, key) => through('get', key, () => raw.get(where, key)),
    set: (where, key, value) => through('set', key, () => raw.set(where, key, value)),
    delete: (where, key) => through('delete', key, () => raw.delete(where, key)),
    entries: (where, prefix, after) => raw.entries(where, prefix, after),
    compareAndSet: (where, swap) => through('compareAndSet', swap.key, () => raw.compareAndSet(where, swap)),
  };
}

describe('the counts equal a recount, in UTF-8 bytes', () => {
  it('after each kind of write', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState(raw, lowered({ stateKeys: 3 }));
    const check_ = () => check(raw);
    await store.set(at('a'), 'é', '"abc"');
    await check_();
    await store.set(at('a'), 'é', '"abcdefgh"');
    await check_();
    await store.set(at('a'), 'é', '"abcdefgh"');
    await check_();
    await store.set(at('a'), 'é', '"a"');
    await check_();
    await store.delete(at('a'), 'missing');
    await check_();
    expect(await store.compareAndSet(at('a'), { key: 'é', expected: '"nope"', value: '"x"' })).toBe(false);
    await check_();
    expect(await store.compareAndSet(at('a'), { key: 'é', expected: '"a"', value: '"xyz"' })).toBe(true);
    await check_();
    await store.set(at('a'), 'b', '1');
    await store.set(at('a'), 'c', '1');
    await expect(store.set(at('a'), 'd', '1')).rejects.toThrow('would hold');
    await check_();
    await store.delete(at('a'), 'b');
    await check_();
  });

  it('after a set the store throws on before it wrote, the counts stay high', async () => {
    const raw = memoryModuleState();
    let armed = true;
    const store = limitedModuleState(
      failingStore(raw, (call) => {
        if (call === 'set' && armed) {
          armed = false;
          return 'before';
        }
        return undefined;
      }),
    );
    await expect(store.set(at('a'), 'k', '"v"')).rejects.toThrow('set failed before');
    await checkNeverBelow(raw);
    await store.set(at('a'), 'k', '"v"');
    await checkNeverBelow(raw);
  });

  it('after a set that wrote and then threw, the counts are not below a recount and the first error is thrown', async () => {
    const raw = memoryModuleState();
    let stateSwaps = 0;
    const store = limitedModuleState(
      failingStore(raw, (call, key) => {
        if (call === 'set') return 'after';
        if (call === 'compareAndSet' && key.startsWith('state:')) return ++stateSwaps === 2 ? 'before' : undefined;
        return undefined;
      }),
    );
    await expect(store.set(at('a'), 'k', '"v"')).rejects.toThrow('set failed after');
    expect(await recount(raw, at('a'))).toEqual({ keys: 1, bytes: 4 });
    await checkNeverBelow(raw);
  });

  it('after a write that grew a value and failed between two counts', async () => {
    const raw = memoryModuleState();
    await limitedModuleState(raw).set(at('a'), 'k', '"a"');
    let armed = false;
    const store = limitedModuleState(
      failingStore(raw, (call, key) => (armed && call === 'compareAndSet' && key === 'tenant' ? 'before' : undefined)),
    );
    armed = true;
    await expect(store.set(at('a'), 'k', '"abcdefgh"')).rejects.toThrow('compareAndSet failed before');
    await checkNeverBelow(raw);
  });

  it('after a compare that answered false and one the store threw on', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState(raw);
    await store.set(at('a'), 'k', '"a"');
    expect(await store.compareAndSet(at('a'), { key: 'k', expected: '"a"', value: '"bigger"' })).toBe(true);
    await check(raw);
    const refusing: ModuleStateStore = {
      get: (w, k) => raw.get(w, k),
      set: (w, k, v) => raw.set(w, k, v),
      delete: (w, k) => raw.delete(w, k),
      entries: (w, p, a) => raw.entries(w, p, a),
      compareAndSet: async (w, swap) => (swap.key === 'k' ? false : raw.compareAndSet(w, swap)),
    };
    const wrapped = limitedModuleState(refusing);
    expect(await wrapped.compareAndSet(at('a'), { key: 'k', expected: '"bigger"', value: '"even bigger"' })).toBe(false);
    await checkNeverBelow(raw);
  });

  it('after a count that never accepts a swap, what was added at wider levels is given back', async () => {
    const raw = memoryModuleState();
    const never: ModuleStateStore = {
      ...raw,
      get: (w, k) => raw.get(w, k),
      compareAndSet: async (w, swap) => (swap.key.startsWith('state:') ? false : raw.compareAndSet(w, swap)),
    };
    await expect(limitedModuleState(never).set(at('a'), 'k', '"v"')).rejects.toThrow('never accepted');
    expect(await moduleAndTenantBytes(raw)).toEqual([0, 0]);
  });

  it('names the limit a write passes even when reading a narrower count throws', async () => {
    const raw = memoryModuleState();
    await raw.set(countsAt(), 'module:@lf/keeper', 'not a number');
    const store = limitedModuleState(raw, lowered({ tenantBytes: 10 }));
    await expect(store.set(at('a'), 'k', '"1234567890"')).rejects.toThrow("this tenant's module state would hold 13 bytes; it may hold 10");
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
