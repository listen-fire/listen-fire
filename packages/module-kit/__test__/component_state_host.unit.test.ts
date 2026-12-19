// The handle a module is lent for one call, on the host's side: its limits, its
// refusals and its turns, with no component in the way (the methods are called
// on the object directly). The same bounds and texts as
// crates/module-component/src/state.rs.

import {
  CALL_SCOPE,
  CALL_SCOPE_VERSION,
  IN_FLIGHT_PER_CALL,
  READS_PER_CALL,
  STORE_CALLS_AT_ONCE,
  WAITING_PER_CALL,
  WRITES_PER_CALL,
  callScope,
  STORE_FAILED,
  callScopeVersionRefusal,
} from '../component_state_host';
import type { OpenHandle } from '../component_state_host';
import { limitedModuleState, memoryModuleState } from '../module_state';
import type { ModuleStateStore, StateAt } from '../module_state';
import type { Lending } from '../state_lending';

const TENANT = 't1';
const at = (stateId: string): StateAt => ({ tenant: TENANT, stateId, module: '@lf/keeper' });

/** A lending of the embedder's `store`, wrapped as a loader wraps it. */
const readWrite = (store: ModuleStateStore, stateId = 's1'): Lending => ({ state: { kind: 'readWrite', place: { store: limitedModuleState(store), at: at(stateId) } }, run: undefined });
const readOnly = (store: ModuleStateStore): Lending => ({
  state: { kind: 'read', place: { store: limitedModuleState(store), at: at('s1') }, writesRefused: 'module state is read only in a "describe" call' },
  run: undefined,
});

/** What a handle throws, which is a text and never an Error. */
const thrown = (call: Promise<unknown>): Promise<unknown> => call.then(() => undefined, (refusal: unknown) => refusal);

/** A store whose `get` waits until the test opens the gate, and that counts what reaches it. */
function gatedStore(raw: ModuleStateStore = memoryModuleState()) {
  let open = false;
  let release: Array<() => void> = [];
  const seen = { gets: 0, inStore: 0, mostInStore: 0, writes: 0 };
  const store: ModuleStateStore = {
    get: async (where, key) => {
      seen.gets += 1;
      seen.inStore += 1;
      seen.mostInStore = Math.max(seen.mostInStore, seen.inStore);
      try {
        if (!open) await new Promise<void>((resolve) => release.push(resolve));
        return await raw.get(where, key);
      } finally {
        seen.inStore -= 1;
      }
    },
    entries: (where, prefix, after) => raw.entries(where, prefix, after),
    write: (where, change) => (seen.writes++, raw.write(where, change)),
    deleteState: (of) => raw.deleteState(of),
    deleteModule: (of) => raw.deleteModule(of),
  };
  return {
    store,
    seen,
    open: () => {
      open = true;
      for (const resolve of release.splice(0)) resolve();
    },
    close: () => {
      open = false;
      release = [];
    },
  };
}

const tick = (ms = 10) => new Promise<void>((resolve) => setTimeout(resolve, ms));

describe('a handle lent read and write', () => {
  it('writes and reads back, pages entries and swaps from unset', async () => {
    const { handle } = callScope().open(readWrite(memoryModuleState()));
    await handle.set('k', '"v"');
    expect(await handle.get('k')).toBe('"v"');
    expect(await handle.get('missing')).toBeUndefined();
    expect(await handle.compareAndSet('fresh', undefined, '1')).toBe(true);
    expect(await handle.compareAndSet('fresh', undefined, '2')).toBe(false);
    await handle.delete('k');
    expect(await handle.get('k')).toBeUndefined();

    const big = (letter: string) => `"${letter.repeat(262_142)}"`;
    for (const letter of ['a', 'b', 'c', 'd']) await handle.set(`p/${letter}`, big(letter));
    const first = await handle.entries('p/', undefined);
    expect(first.entries.map((entry) => entry.key)).toEqual(['p/a', 'p/b', 'p/c']);
    const second = await handle.entries('p/', first.next);
    expect(second.entries.map((entry) => entry.key)).toEqual(['p/d']);
    expect(second.next).toBeUndefined();
  });

  it('reads only its own state', async () => {
    const store = memoryModuleState();
    const scope = callScope();
    const one = scope.open(readWrite(store, 's1')).handle;
    const two = scope.open(readWrite(store, 's2')).handle;
    await one.set('mine', '1');
    await two.set('mine', '2');
    expect(await one.get('mine')).toBe('1');
    expect(await two.get('mine')).toBe('2');
    expect((await one.entries('', undefined)).entries).toHaveLength(1);
  });

  it('answers a store failure as the fixed text, and a refusal as the text itself', async () => {
    const store: ModuleStateStore = { ...memoryModuleState(), get: async () => Promise.reject(new Error('the disk is gone')) };
    const { handle } = callScope({ log: { error: () => {} } }).open(readWrite(store));
    expect(await thrown(handle.get('k'))).toBe('the module state store failed');
    expect(await thrown(handle.get(''))).toBe('a module state key is 1 to 512 bytes; this one is 0');
  });
});

describe('a handle lent read only', () => {
  it('reads, and every writing function refuses with the lending text and reaches no store', async () => {
    const gated = gatedStore();
    gated.open();
    const { handle } = callScope().open(readOnly(gated.store));
    expect(await handle.get('k')).toBeUndefined();
    expect((await handle.entries('', undefined)).entries).toEqual([]);
    const text = 'module state is read only in a "describe" call';
    expect(await thrown(handle.set('k', '1'))).toBe(text);
    expect(await thrown(handle.delete('k'))).toBe(text);
    expect(await thrown(handle.compareAndSet('k', undefined, '1'))).toBe(text);
    expect(gated.seen.writes).toBe(0);
  });

  it('does not count a refused write against the call', async () => {
    const { handle } = callScope().open(readOnly(memoryModuleState()));
    for (let each = 0; each < WRITES_PER_CALL + 5; each += 1) expect(await thrown(handle.set('k', '1'))).toBe('module state is read only in a "describe" call');
  });
});

describe('a handle lent nothing', () => {
  it('refuses every function with why', async () => {
    const { handle } = callScope().open({ state: { kind: 'refused', why: 'module state is not lent to a "poll" call' }, run: undefined });
    const why = 'module state is not lent to a "poll" call';
    expect(await thrown(handle.get('k'))).toBe(why);
    expect(await thrown(handle.set('k', '1'))).toBe(why);
    expect(await thrown(handle.delete('k'))).toBe(why);
    expect(await thrown(handle.entries('', undefined))).toBe(why);
    expect(await thrown(handle.compareAndSet('k', undefined, '1'))).toBe(why);
  });
});

describe('a page of entries', () => {
  it("reaches the module as a fresh object with only the documented fields, whatever else the store's page carries", async () => {
    const page = { entries: [{ key: 'a', value: '1', place: 7 }], next: undefined, connection: 'db.internal.example' };
    const store: ModuleStateStore = { ...memoryModuleState(), entries: async () => page };
    const { handle } = callScope().open(readWrite(store));
    const answered = await handle.entries('', undefined);
    expect(answered).toEqual({ entries: [{ key: 'a', value: '1' }], next: undefined });
    expect(Object.keys(answered).sort()).toEqual(['entries', 'next']);
    expect(Object.keys(answered.entries[0] ?? {}).sort()).toEqual(['key', 'value']);
    expect(answered).not.toBe(page);
  });
});

describe('a store that fails', () => {
  const DOWN = 'connect to db.internal.example:5432 refused';
  const down = (failure: unknown): ModuleStateStore => {
    const fail = async (): Promise<never> => {
      throw failure;
    };
    return { get: fail, entries: fail, write: fail, deleteState: fail, deleteModule: fail };
  };

  it('tells the module only that it failed, whatever it threw, and gives its text to the log', async () => {
    for (const failure of [new Error(DOWN), DOWN]) {
      const logged: string[] = [];
      const { handle } = callScope({ log: { error: (message) => logged.push(message) } }).open(readWrite(down(failure)));
      expect(STORE_FAILED).toBe('the module state store failed');
      expect(await thrown(handle.get('k'))).toBe(STORE_FAILED);
      expect(await thrown(handle.set('k', '1'))).toBe(STORE_FAILED);
      expect(await thrown(handle.delete('k'))).toBe(STORE_FAILED);
      expect(await thrown(handle.entries('', undefined))).toBe(STORE_FAILED);
      expect(await thrown(handle.compareAndSet('k', undefined, '1'))).toBe(STORE_FAILED);
      expect(logged).toEqual(Array(5).fill(`${STORE_FAILED}: ${DOWN}`));
    }
  });

  it("still tells the module a refusal of the kit's own limits wrapper in its own words, and logs nothing", async () => {
    const logged: string[] = [];
    const { handle } = callScope({ log: { error: (message) => logged.push(message) } }).open(readWrite(memoryModuleState()));
    expect(await thrown(handle.set('k', 'not json'))).toBe('the value of "k" is not JSON');
    expect(logged).toEqual([]);
  });
});

describe('sizes are UTF-8 bytes, checked before anything else', () => {
  it('refuses a key of 257 two byte characters and accepts 512 one byte characters', async () => {
    const { handle } = callScope().open(readWrite(memoryModuleState()));
    expect(await thrown(handle.get('é'.repeat(257)))).toBe('a module state key is 1 to 512 bytes; this one is 514');
    expect(await thrown(handle.get('k'.repeat(512)))).toBeUndefined();
    expect(await thrown(handle.get('k'.repeat(513)))).toBe('a module state key is 1 to 512 bytes; this one is 513');
  });

  it('refuses a prefix and a cursor by their bytes', async () => {
    const { handle } = callScope().open(readWrite(memoryModuleState()));
    expect(await thrown(handle.entries('é'.repeat(257), undefined))).toBe('a module state prefix is at most 512 bytes; this one is 514');
    expect(await thrown(handle.entries('', 'é'.repeat(33)))).toBe('a module state cursor is at most 64 bytes; this one is 66');
    // at the limit the size is accepted; the store then says it gave no such cursor
    expect(await thrown(handle.entries('p'.repeat(512), '1'.repeat(64)))).toBe(`"${'1'.repeat(64)}" is not a cursor this module state gave`);
  });

  it('refuses a value of 262146 bytes and accepts one of 262144', async () => {
    const { handle } = callScope().open(readWrite(memoryModuleState()));
    expect(await thrown(handle.set('k', `"${'é'.repeat(131_071)}"`))).toBeUndefined();
    expect(await thrown(handle.set('k', `"${'é'.repeat(131_072)}"`))).toBe('the value of "k" is 262146 bytes; a module state value may be at most 262144 bytes');
  });

  it('refuses a compare and set by its expected value first, then its value', async () => {
    const { handle } = callScope().open(readWrite(memoryModuleState()));
    const over = `"${'é'.repeat(131_072)}"`;
    expect(await thrown(handle.compareAndSet('k', over, over))).toBe('the expected value of "k" is 262146 bytes; a module state value may be at most 262144 bytes');
    expect(await thrown(handle.compareAndSet('k', undefined, over))).toBe('the value of "k" is 262146 bytes; a module state value may be at most 262144 bytes');
    expect(await thrown(handle.compareAndSet('', undefined, over))).toBe('a module state key is 1 to 512 bytes; this one is 0');
  });

  it('every writing function takes a key and a value at exactly the limit, and refuses one over and an empty key', async () => {
    const { handle } = callScope().open(readWrite(memoryModuleState()));
    const atLimit = 'k'.repeat(512);
    const valueAtLimit = `"${'x'.repeat(262_142)}"`;
    const valueOver = `"${'x'.repeat(262_143)}"`;
    const keyText = (n: number) => `a module state key is 1 to 512 bytes; this one is ${n}`;
    const valueText = (key: string) => `the value of "${key}" is 262145 bytes; a module state value may be at most 262144 bytes`;

    expect(await thrown(handle.set(atLimit, valueAtLimit))).toBeUndefined();
    expect(await thrown(handle.set(`${atLimit}k`, '1'))).toBe(keyText(513));
    expect(await thrown(handle.set('', '1'))).toBe(keyText(0));
    expect(await thrown(handle.set('k', valueOver))).toBe(valueText('k'));

    expect(await thrown(handle.compareAndSet(atLimit, valueAtLimit, valueAtLimit))).toBeUndefined();
    expect(await thrown(handle.compareAndSet(`${atLimit}k`, undefined, '1'))).toBe(keyText(513));
    expect(await thrown(handle.compareAndSet('', undefined, '1'))).toBe(keyText(0));
    expect(await thrown(handle.compareAndSet('k', undefined, valueOver))).toBe(valueText('k'));
    expect(await thrown(handle.compareAndSet('k', valueOver, '1'))).toBe('the expected value of "k" is 262145 bytes; a module state value may be at most 262144 bytes');

    expect(await thrown(handle.delete(atLimit))).toBeUndefined();
    expect(await thrown(handle.delete(`${atLimit}k`))).toBe(keyText(513));
    expect(await thrown(handle.delete(''))).toBe(keyText(0));
  });

  it('a refused size reaches neither the count nor the store', async () => {
    const gated = gatedStore();
    gated.open();
    const { handle } = callScope().open(readWrite(gated.store));
    expect(await thrown(handle.get(''))).toMatch(/this one is 0/);
    expect(await thrown(handle.set('k', 'é'.repeat(262_145)))).toMatch(/262146|524290/);
    expect(gated.seen.gets).toBe(0);
    for (let each = 0; each < READS_PER_CALL; each += 1) await handle.get('k');
    expect(await thrown(handle.get('k'))).toBe('this call made 10000 reads of module state, the most one call may');
  });
});

describe('how much one call may do', () => {
  it('refuses the 1001st write and lets 1000 reach the store', async () => {
    const gated = gatedStore();
    gated.open();
    const { handle } = callScope().open(readWrite(gated.store));
    for (let each = 0; each < WRITES_PER_CALL; each += 1) await handle.set(`k${each % 7}`, '1');
    expect(gated.seen.writes).toBe(1000);
    expect(await thrown(handle.set('k', '1'))).toBe('this call made 1000 writes to module state, the most one call may');
    expect(await thrown(handle.delete('k'))).toBe('this call made 1000 writes to module state, the most one call may');
    expect(await thrown(handle.compareAndSet('k', undefined, '1'))).toBe('this call made 1000 writes to module state, the most one call may');
    expect(gated.seen.writes).toBe(1000);
    expect(await handle.get('k0')).toBe('1');
  });

  it('refuses the 10001st read and lets 10000 reach the store, entries counting as a read', async () => {
    const gated = gatedStore();
    gated.open();
    const { handle } = callScope().open(readWrite(gated.store));
    for (let each = 0; each < READS_PER_CALL - 1; each += 1) await handle.get('k');
    await handle.entries('', undefined);
    expect(gated.seen.gets).toBe(READS_PER_CALL - 1);
    expect(await thrown(handle.get('k'))).toBe('this call made 10000 reads of module state, the most one call may');
    expect(await thrown(handle.entries('', undefined))).toBe('this call made 10000 reads of module state, the most one call may');
    expect(gated.seen.gets).toBe(READS_PER_CALL - 1);
  });

  it('has the limits listen-fire has', () => {
    expect([WRITES_PER_CALL, READS_PER_CALL, IN_FLIGHT_PER_CALL, WAITING_PER_CALL, STORE_CALLS_AT_ONCE]).toEqual([1000, 10_000, 16, 256, 4]);
  });
});

describe('turns', () => {
  it('lets 4 of 300 reads at once into the store, holds 16 of the call, makes 256 wait and refuses the rest at once', async () => {
    const gated = gatedStore();
    const { handle } = callScope().open(readWrite(gated.store));
    const reads = Array.from({ length: 300 }, (_, each) => thrown(handle.get(`k${each}`)));
    await tick(30);
    expect(gated.seen.inStore).toBe(STORE_CALLS_AT_ONCE);
    const refusals = await Promise.race([Promise.all(reads.slice(272)), tick(500).then(() => 'late')]);
    expect(refusals).toEqual(Array.from({ length: 28 }, () => 'more than 256 module state calls are waiting in this call'));
    gated.open();
    expect(await Promise.all(reads.slice(0, 272))).toEqual(Array.from({ length: 272 }, () => undefined));
    expect(gated.seen.gets).toBe(272);
    expect(gated.seen.mostInStore).toBe(STORE_CALLS_AT_ONCE);
  });
});

describe('a handle at the end of its call', () => {
  const ended = 'this call has ended';

  it('refuses every function', async () => {
    const gated = gatedStore();
    gated.open();
    const open = callScope().open(readWrite(gated.store));
    open.close();
    const { handle } = open;
    expect(await thrown(handle.get('k'))).toBe(ended);
    expect(await thrown(handle.set('k', '1'))).toBe(ended);
    expect(await thrown(handle.delete('k'))).toBe(ended);
    expect(await thrown(handle.entries('', undefined))).toBe(ended);
    expect(await thrown(handle.compareAndSet('k', undefined, '1'))).toBe(ended);
    expect(gated.seen.gets + gated.seen.writes).toBe(0);
  });

  it('refuses a call whose size is wrong with the size, before it asks whether the call ended', async () => {
    const open = callScope().open(readWrite(memoryModuleState()));
    open.close();
    expect(await thrown(open.handle.get(''))).toBe('a module state key is 1 to 512 bytes; this one is 0');
  });

  it('refuses a call that was waiting for a turn, which reaches no store', async () => {
    const gated = gatedStore();
    const open = callScope().open(readWrite(gated.store));
    const reads = Array.from({ length: 24 }, (_, each) => thrown(open.handle.get(`k${each}`)));
    await tick(30);
    expect(gated.seen.gets).toBe(STORE_CALLS_AT_ONCE);
    open.close();
    gated.open();
    const answers = await Promise.all(reads);
    expect(answers.filter((answer) => answer === ended)).toHaveLength(20);
    expect(gated.seen.gets).toBe(STORE_CALLS_AT_ONCE);
  });

  it('returns the process turns of a call that was abandoned, so another handle is answered and all four are free after', async () => {
    const gated = gatedStore();
    const scope = callScope();
    const a: OpenHandle = scope.open(readWrite(gated.store, 'a'));
    const first = Array.from({ length: 4 }, (_, each) => thrown(a.handle.get(`in${each}`)));
    await tick(20);
    expect(gated.seen.inStore).toBe(4);
    const queued = Array.from({ length: 4 }, (_, each) => thrown(a.handle.get(`queued${each}`)));
    await tick(20);
    a.close();
    const b = scope.open(readWrite(gated.store, 'b'));
    const other = thrown(b.handle.get('k'));
    gated.open();
    expect(await Promise.race([other, tick(1000).then(() => 'never answered')])).toBeUndefined();
    await Promise.all([...first, ...queued]);
    expect(gated.seen.gets).toBe(4 + 1);

    gated.close();
    const c = scope.open(readWrite(gated.store, 'c'));
    const together = Array.from({ length: 4 }, (_, each) => thrown(c.handle.get(`k${each}`)));
    await tick(30);
    expect(gated.seen.inStore).toBe(4);
    gated.open();
    await Promise.all(together);
  });

  it('does not write for a call that was waiting on a turn when its handle closed', async () => {
    const gated = gatedStore();
    const open = callScope().open(readWrite(gated.store));
    const holding = Array.from({ length: 4 }, (_, each) => thrown(open.handle.get(`k${each}`)));
    await tick(20);
    const waiting = thrown(open.handle.set('late', '1'));
    await tick(20);
    open.close();
    gated.open();
    expect(await waiting).toBe(ended);
    await Promise.all(holding);
    expect(gated.seen.writes).toBe(0);
  });
});

describe('the second write of a compareAndSet when its call ends (I4)', () => {
  it('is not made: the module is told the call ended, and the store saw one write', async () => {
    const raw = memoryModuleState();
    await limitedModuleState(raw).set(at('s1'), 'k', '{ "a": 1 }');
    let release: (() => void) | undefined;
    const writes: string[] = [];
    const slow: ModuleStateStore = {
      ...raw,
      write: async (where, change) => {
        writes.push(change.key);
        const answer = await raw.write(where, change);
        // The first write answers `changed`, and its answer arrives after the call ended.
        if (writes.length === 1) await new Promise<void>((resolve) => (release = resolve));
        return answer;
      },
    };
    const open = callScope({ log: { error: () => undefined } }).open(readWrite(slow));
    const swapped = thrown(open.handle.compareAndSet('k', '{"a":1}', '"late"'));
    await tick(10);
    open.close();
    release?.();
    expect(await swapped).toBe('this call has ended');
    expect(writes).toEqual(['k']);
    expect(await raw.get(at('s1'), 'k')).toBe('{ "a": 1 }');
  });
});

describe('a store call still running at its call deadline', () => {
  it('answers the module at the deadline, and holds its process turn until the store settles, so no fifth statement starts', async () => {
    const gated = gatedStore();
    const scope = callScope();
    const late = scope.open(readWrite(gated.store, 'a'), Date.now() + 40);
    const reads = Array.from({ length: 4 }, (_, each) => thrown(late.handle.get(`k${each}`)));
    await tick(20);
    expect(gated.seen.inStore).toBe(STORE_CALLS_AT_ONCE);
    expect(await Promise.race([Promise.all(reads), tick(500).then(() => 'not answered at the deadline')])).toEqual(Array(4).fill('this call has ended'));
    const other = scope.open(readWrite(gated.store, 'b'));
    const waiting = thrown(other.handle.get('k'));
    await tick(30);
    expect(gated.seen.gets).toBe(4);
    gated.open();
    expect(await waiting).toBeUndefined();
    expect(gated.seen.gets).toBe(5);
    expect(gated.seen.mostInStore).toBe(STORE_CALLS_AT_ONCE);
    expect(await thrown(late.handle.set('k', '1'))).toBe('this call has ended');
    expect(gated.seen.writes).toBe(0);
  });
});

describe('a key the store could not hold', () => {
  it('is refused before the call is counted or the store asked', async () => {
    const gated = gatedStore();
    gated.open();
    const { handle } = callScope().open(readWrite(gated.store));
    for (const key of ['a\u0000b', 'a\ud800']) {
      expect(await thrown(handle.set(key, '1'))).toBe('a module state key may not hold U+0000 or a lone surrogate');
      expect(await thrown(handle.get(key))).toBe('a module state key may not hold U+0000 or a lone surrogate');
    }
    expect(gated.seen).toMatchObject({ gets: 0, writes: 0 });
  });
});

describe('a handle past its call deadline', () => {
  it('refuses every function once the instant has passed, though its call has not been closed', async () => {
    const gated = gatedStore();
    gated.open();
    const { handle } = callScope().open(readWrite(gated.store), Date.now() + 40);
    expect(await thrown(handle.set('k', '1'))).toBeUndefined();
    await tick(80);
    expect(await thrown(handle.get('k'))).toBe('this call has ended');
    expect(await thrown(handle.set('k', '2'))).toBe('this call has ended');
    expect(await thrown(handle.compareAndSet('k', undefined, '2'))).toBe('this call has ended');
    expect(gated.seen.writes).toBe(1);
  });
});

describe('the version a component imports', () => {
  it('names the interface, the version asked and the version lent', () => {
    expect(CALL_SCOPE).toBe('lf:module/call-scope');
    expect(CALL_SCOPE_VERSION).toBe('0.1.0');
    expect(callScopeVersionRefusal(['lf:module/call-scope@0.2.0'])).toBe(
      "imports lf:module/call-scope at version 0.2.0, and this host lends it at version 0.1.0 (the one module-kit's world imports): build it against the module-kit this host is from",
    );
    expect(callScopeVersionRefusal(['lf:module/call-scope'])).toMatch(/at version \(none\)/);
  });

  it('accepts the version lent and any other interface', () => {
    expect(callScopeVersionRefusal(['lf:module/call-scope@0.1.0'])).toBeUndefined();
    expect(callScopeVersionRefusal(['wasi:random/random@0.3.0'])).toBeUndefined();
  });

  it('lends the class jco imports', () => {
    expect(Object.keys(callScope().imports)).toEqual(['CallCtx']);
  });
});
