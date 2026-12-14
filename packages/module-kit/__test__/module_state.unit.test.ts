// The kit's memory store and the limits `limitedModuleState` puts on any store.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { limitedModuleState, memoryModuleState, utf8Bytes, STATE_LIMITS } from '../module_state';
import type { ModuleStateStore, StateAt, StateLimits } from '../module_state';

const at = (stateId: string, module = '@lf/keeper', tenant = 't1'): StateAt => ({ tenant, stateId, module });
const lowered = (change: Partial<StateLimits>): StateLimits => ({ ...STATE_LIMITS, ...change });

async function allEntries(store: Pick<ModuleStateStore, 'entries'>, where: StateAt, prefix = '') {
  const found: Array<{ key: string; value: string }> = [];
  for (let after: string | undefined; ; ) {
    const page = await store.entries(where, prefix, after);
    found.push(...page.entries);
    if (page.next === undefined) return found;
    after = page.next;
  }
}

const NO_ROOM: StateLimits = { stateKeys: 0, stateBytes: 0, moduleBytes: 0, tenantBytes: 0 };

/** What the store counts for a state: a write of a fresh key with no room is refused, and says what the state would hold. */
async function counted(raw: ModuleStateStore, where: StateAt) {
  const answer = await raw.write(where, { key: 'probe', value: '0', only: undefined, limits: NO_ROOM });
  if (answer.kind !== 'refused' || answer.limit !== 'state') throw new Error(`the probe was answered ${JSON.stringify(answer)}`);
  return { keys: answer.keys - 1, bytes: answer.bytes - 6 };
}

async function recount(store: Pick<ModuleStateStore, 'entries'>, where: StateAt) {
  const found = await allEntries(store, where);
  return { keys: found.length, bytes: found.reduce((sum, entry) => sum + utf8Bytes(entry.key) + utf8Bytes(entry.value), 0) };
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
    const big = JSON.stringify('x'.repeat(260_000));
    for (const key of ['1', '2', '3', '4', '5']) await store.set(at('a'), key, big);
    const first = await store.entries(at('a'), '', undefined);
    expect(first.entries.map((entry) => entry.key)).toEqual(['1', '2', '3', '4']);
    expect(first.next).toBeDefined();
    const second = await store.entries(at('a'), '', first.next);
    expect(second.entries.map((entry) => entry.key)).toEqual(['5']);
    expect(second.next).toBeUndefined();
  });

  it('answers a first entry larger than a page', async () => {
    const raw = memoryModuleState();
    for (const [key, value] of [['big', JSON.stringify('x'.repeat(1_100_000))], ['small', '1']]) await raw.write(at('a'), { key, value, only: undefined, limits: STATE_LIMITS });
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

  it('reads a list cursor as Rust reads an i64: a sign, decimal digits, in range, in the store and in the wrapper', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState(raw);
    await store.set(at('a'), 'k', '1');
    for (const after of ['', '0x10', '1e1', '1.5', ' 1', '5 ', '1_000', '+', '-', '9223372036854775808', '-9223372036854775809']) {
      await expect(raw.entries(at('a'), '', after)).rejects.toThrow(`"${after}" is not a cursor this module state gave`);
      await expect(store.entries(at('a'), '', after)).rejects.toThrow(`"${after}" is not a cursor this module state gave`);
    }
    for (const after of ['0', '+0', '-5', '-9223372036854775808']) expect((await store.entries(at('a'), '', after)).entries).toHaveLength(1);
    for (const after of ['+5', '9223372036854775807']) expect((await store.entries(at('a'), '', after)).entries).toHaveLength(0);
  });
});

describe('the totals', () => {
  it('refuses a state past its keys, and past its bytes, with the exact text', async () => {
    const keys = limitedModuleState(memoryModuleState(), { limits: lowered({ stateKeys: 2 }) });
    await keys.set(at('a'), 'a', '1');
    await keys.set(at('a'), 'b', '1');
    await expect(keys.set(at('a'), 'c', '1')).rejects.toThrow(
      "this credential's state for @lf/keeper would hold 3 keys and 6 bytes; one state may hold 2 keys and 16777216 bytes",
    );
    await keys.set(at('a'), 'b', '2');
    const bytes = limitedModuleState(memoryModuleState(), { limits: lowered({ stateBytes: 10 }) });
    await bytes.set(at('a'), 'k', '"12345"');
    await expect(bytes.set(at('a'), 'j', '"1234"')).rejects.toThrow(
      "this credential's state for @lf/keeper would hold 2 keys and 15 bytes; one state may hold 10000 keys and 10 bytes",
    );
  });

  it('refuses a module past its share across two state ids', async () => {
    const store = limitedModuleState(memoryModuleState(), { limits: lowered({ moduleBytes: 10 }) });
    await store.set(at('a'), 'k', '"12345"');
    await expect(store.set(at('b'), 'k', '"12345"')).rejects.toThrow(
      '@lf/keeper would hold 16 bytes of this tenant\'s module state; one module may hold 10',
    );
    await store.set(at('b', '@lf/other'), 'k', '"12345"');
  });

  it('refuses a tenant past its total across two modules', async () => {
    const store = limitedModuleState(memoryModuleState(), { limits: lowered({ tenantBytes: 10 }) });
    await store.set(at('a'), 'k', '"12345"');
    await expect(store.set(at('a', '@lf/other'), 'k', '"12345"')).rejects.toThrow("this tenant's module state would hold 16 bytes; it may hold 10");
    await store.set(at('a', '@lf/other', 't2'), 'k', '"12345"');
  });

  it('names the narrowest limit a write passes, as Rust does', async () => {
    const store = limitedModuleState(memoryModuleState(), { limits: lowered({ stateKeys: 1, moduleBytes: 10, tenantBytes: 10 }) });
    await store.set(at('a'), 'k', '"12345"');
    await expect(store.set(at('a'), 'j', '"12345"')).rejects.toThrow("this credential's state for @lf/keeper would hold 2 keys and 16 bytes");
    await expect(store.set(at('b'), 'j', '"12345"')).rejects.toThrow("@lf/keeper would hold 16 bytes of this tenant's module state; one module may hold 10");
  });

  it('a refused write changes nothing the store holds or counts', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState(raw, { limits: lowered({ moduleBytes: 10 }) });
    await store.set(at('a'), 'k', '"12345"');
    await expect(store.set(at('b'), 'k', '"12345"')).rejects.toThrow('would hold');
    expect(await counted(raw, at('b'))).toEqual({ keys: 0, bytes: 0 });
    expect(await raw.get(at('b'), 'k')).toBeUndefined();
    expect(await counted(raw, at('a'))).toEqual(await recount(raw, at('a')));
    expect(await raw.deleteModule({ tenant: 't1', module: '@lf/keeper' })).toEqual({ keys: 1, states: 1 });
  });

  it('the counts equal a recount, in UTF-8 bytes, after each kind of write', async () => {
    const raw = memoryModuleState();
    const store = limitedModuleState(raw, { limits: lowered({ stateKeys: 3 }) });
    const check = async () => expect(await counted(raw, at('a'))).toEqual(await recount(raw, at('a')));
    await store.set(at('a'), 'é', '"abc"');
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
    expect(await counted(raw, at('a'))).toEqual({ keys: 2, bytes: utf8Bytes('é"xyz"') + 2 });
  });

  it('a removal of a key never written leaves no count behind', async () => {
    const raw = memoryModuleState();
    await limitedModuleState(raw).delete(at('a'), 'k');
    expect(await raw.deleteModule({ tenant: 't1', module: '@lf/keeper' })).toEqual({ keys: 0, states: 0 });
  });
});

/** A store whose every call waits a turn of the event loop first, so two writes interleave. */
function yieldingStore(raw: ModuleStateStore): ModuleStateStore {
  const turn = () => new Promise<void>((resolve) => setImmediate(resolve));
  return {
    get: async (where, key) => (await turn(), raw.get(where, key)),
    entries: async (where, prefix, after) => (await turn(), raw.entries(where, prefix, after)),
    write: async (where, change) => (await turn(), raw.write(where, change)),
    deleteState: async (of) => (await turn(), raw.deleteState(of)),
    deleteModule: async (of) => (await turn(), raw.deleteModule(of)),
  };
}

describe('two writes at once that together pass a limit', () => {
  it.each([
    { limit: 'module share', limits: lowered({ moduleBytes: 20 }), other: at('s2', 'M'), text: "M would hold 26 bytes of this tenant's module state; one module may hold 20" },
    { limit: 'tenant', limits: lowered({ tenantBytes: 20 }), other: at('s1', 'N'), text: "this tenant's module state would hold 26 bytes; it may hold 20" },
  ])('refuses exactly one past the $limit', async ({ limits, other, text }) => {
    const raw = memoryModuleState();
    const store = limitedModuleState(yieldingStore(raw), { limits });
    const settled = await Promise.allSettled([store.set(at('s1', 'M'), 'k', '"1234567890"'), store.set(other, 'k', '"1234567890"')]);
    const refused = settled.flatMap((outcome) => (outcome.status === 'rejected' ? [String(outcome.reason)] : []));
    expect(refused).toEqual([`Error: ${text}`]);
  });
});
