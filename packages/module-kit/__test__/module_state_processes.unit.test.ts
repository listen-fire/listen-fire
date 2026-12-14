// Several processes over one store. Each process is its own store object
// forwarding to one memory store, so each has its own write queue, as two Node
// processes over one database do. After every case each count equals what a
// listing of the store finds, or, where a store call failed, is never below it.

import { DELETE_KEY_GAVE_UP, DELETE_ROUNDS_GAVE_UP, limitedModuleState, memoryModuleState, PAGE_BYTES, STATE_LIMITS, utf8Bytes } from '../module_state';
import type { LimitedModuleState, ModuleStateStore, StateAt, StateLimits, StoreSwap } from '../module_state';

const TENANT = 't';
const MODULE = '@probe/prober';
const at = (stateId: string, module = MODULE): StateAt => ({ tenant: TENANT, stateId, module });
const countsAt: StateAt = { tenant: TENANT, stateId: '', module: '' };
const lowered = (change: Partial<StateLimits>): StateLimits => ({ ...STATE_LIMITS, ...change });

type Call = 'get' | 'entries' | 'compareAndSet';
interface Reached {
  call: Call;
  at: StateAt;
  key: string;
  swap?: StoreSwap;
}
/** What a process does around each store call: wait, throw, or both. */
type Around = (reached: Reached) => Promise<void> | void;

/** Another process's store object over the same memory store. */
function otherProcess(raw: ModuleStateStore, around: Around = () => undefined): ModuleStateStore {
  return {
    get: async (where, key) => {
      await around({ call: 'get', at: where, key });
      return raw.get(where, key);
    },
    entries: async (where, prefix, after) => {
      await around({ call: 'entries', at: where, key: prefix });
      return raw.entries(where, prefix, after);
    },
    compareAndSet: async (where, swap) => {
      await around({ call: 'compareAndSet', at: where, key: swap.key, swap });
      return raw.compareAndSet(where, swap);
    },
  };
}

const wrap = (store: ModuleStateStore, limits: StateLimits = STATE_LIMITS): LimitedModuleState => limitedModuleState(store, { limits });

const isValueWrite = (reached: Reached): boolean => reached.call === 'compareAndSet' && reached.at.stateId !== '';
const isRemoval = (reached: Reached): boolean => isValueWrite(reached) && reached.swap?.value === undefined;

function gate() {
  let open: () => void = () => undefined;
  let reached: () => void = () => undefined;
  const opened = new Promise<void>((resolve) => (open = resolve));
  const arrived = new Promise<void>((resolve) => (reached = resolve));
  return {
    arrived,
    open,
    wait: async () => {
      reached();
      await opened;
    },
  };
}

async function listing(raw: ModuleStateStore, where: StateAt) {
  const found: Array<{ key: string; value: string }> = [];
  for (let after: string | undefined; ; ) {
    const page = await raw.entries(where, '', after);
    found.push(...page.entries);
    if (page.next === undefined) return found;
    after = page.next;
  }
}

const usageOf = (found: Array<{ key: string; value: string }>) => ({ keys: found.length, bytes: found.reduce((sum, entry) => sum + utf8Bytes(entry.key) + utf8Bytes(entry.value), 0) });

async function counted(raw: ModuleStateStore, where: StateAt) {
  const text = await raw.get(countsAt, `state:${JSON.stringify([where.stateId, where.module])}`);
  return text === undefined ? { keys: 0, bytes: 0 } : JSON.parse(text);
}

async function totals(raw: ModuleStateStore, module = MODULE) {
  return { module: Number((await raw.get(countsAt, `module:${module}`)) ?? 0), tenant: Number((await raw.get(countsAt, 'tenant')) ?? 0) };
}

/** Each count of `states` and the module and tenant totals equal a listing; answers what differs. */
async function differences(raw: ModuleStateStore, states: StateAt[], how: 'equal' | 'never below' = 'equal'): Promise<string[]> {
  const holds = (count: number, truth: number) => (how === 'equal' ? count === truth : count >= truth);
  const found: string[] = [];
  const byModule = new Map<string, number>();
  let tenant = 0;
  for (const where of states) {
    const truth = usageOf(await listing(raw, where));
    const count = await counted(raw, where);
    if (!holds(count.keys, truth.keys) || !holds(count.bytes, truth.bytes)) found.push(`state ${where.stateId}/${where.module} counts ${JSON.stringify(count)}, holds ${JSON.stringify(truth)}`);
    byModule.set(where.module, (byModule.get(where.module) ?? 0) + truth.bytes);
    tenant += truth.bytes;
  }
  for (const [module, bytes] of byModule) {
    const count = (await totals(raw, module)).module;
    if (!holds(count, bytes)) found.push(`module ${module} counts ${count}, holds ${bytes}`);
  }
  const tenantCount = (await totals(raw)).tenant;
  if (!holds(tenantCount, tenant)) found.push(`tenant counts ${tenantCount}, holds ${tenant}`);
  return found;
}

/** A small seeded generator, so a failing order can be run again. */
function seeded(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296;
  };
}

const turn = () => new Promise<void>((resolve) => setImmediate(resolve));

describe('C1: a delete of a state in one process racing a write in another', () => {
  it('keeps the count key, so deleting the module states finds the late value', async () => {
    const raw = memoryModuleState();
    const late = gate();
    const runProcess = wrap(otherProcess(raw, (reached) => (isValueWrite(reached) && reached.key === 'late' ? late.wait() : undefined)));
    const hostProcess = wrap(otherProcess(raw));
    const w = at('old');
    await hostProcess.set(w, 'first', '"1"');
    const write = runProcess.set(w, 'late', '"written by a run in flight"');
    await late.arrived;
    await hostProcess.deleteState(w);
    late.open();
    await write;
    expect(await listing(raw, w)).toEqual([{ key: 'late', value: '"written by a run in flight"' }]);
    expect(await raw.get(countsAt, `state:${JSON.stringify(['old', MODULE])}`)).toBeDefined();
    expect(await differences(raw, [w])).toEqual([]);
    expect(await hostProcess.deleteModuleState({ tenant: TENANT, module: MODULE })).toEqual({ keys: 1, states: 1 });
    expect(await listing(raw, w)).toEqual([]);
    expect(await listing(raw, countsAt)).toEqual([
      { key: 'tenant', value: '0' },
      { key: `module:${MODULE}`, value: '0' },
    ]);
  });
});

describe('I1: counts across processes', () => {
  it('low: two processes deleting one key lower the counts once, so the sixth key is refused after 20 rounds', async () => {
    const raw = memoryModuleState();
    const limits = lowered({ stateKeys: 5 });
    const p1 = wrap(otherProcess(raw), limits);
    const p2 = wrap(otherProcess(raw), limits);
    const w = at('s');
    for (let i = 0; i < 20; i += 1) {
      await p1.set(w, `keep/${i}`, '1').catch(() => undefined);
      await p1.set(w, `gone/${i}`, '1').catch(() => undefined);
      await Promise.all([p1.delete(w, `gone/${i}`), p2.delete(w, `gone/${i}`)]);
    }
    expect(await differences(raw, [w])).toEqual([]);
    expect(usageOf(await listing(raw, w)).keys).toBe(5);
    await expect(p1.set(w, 'one-more', '1')).rejects.toThrow("this credential's state for @probe/prober would hold 6 keys");
  });

  it('high: two processes writing one new key count it once, after 63 races and a delete', async () => {
    const raw = memoryModuleState();
    const p1 = wrap(otherProcess(raw));
    const p2 = wrap(otherProcess(raw));
    const w = at('s');
    const big = JSON.stringify('x'.repeat(262_140));
    const refused: string[] = [];
    for (let i = 0; i < 63; i += 1) {
      await p1.delete(w, 'k');
      for (const outcome of await Promise.allSettled([p1.set(w, 'k', big), p2.set(w, 'k', big)])) {
        if (outcome.status === 'rejected') refused.push(String(outcome.reason));
      }
    }
    expect(refused).toEqual([]);
    await p1.delete(w, 'k');
    expect(await differences(raw, [w])).toEqual([]);
    expect(await counted(raw, w)).toEqual({ keys: 0, bytes: 0 });
  });

  it('two spellings of one value written in turn from two processes, 50 times', async () => {
    const raw = memoryModuleState();
    const random = seeded(7);
    const shuffled: Around = async () => {
      for (let waits = Math.floor(random() * 3); waits > 0; waits -= 1) await turn();
    };
    const p1 = wrap(otherProcess(raw, shuffled));
    const p2 = wrap(otherProcess(raw, shuffled));
    const w = at('s');
    await p1.set(w, 'k', '{"a":1}');
    for (let i = 0; i < 50; i += 1) {
      const answers = await Promise.all([
        p1.compareAndSet(w, { key: 'k', expected: '{"a":1}', value: '{ "a": 1 }' }),
        p2.compareAndSet(w, { key: 'k', expected: '{ "a": 1 }', value: '{"a":1}' }),
      ]);
      expect(answers).toEqual([true, true]);
    }
    expect(await differences(raw, [w])).toEqual([]);
  });
});

describe('three processes writing and deleting in a seeded order around every store call', () => {
  const STATES = [at('s1', 'M'), at('s2', 'M'), at('s1', 'N')];
  const limits: StateLimits = { stateKeys: 4, stateBytes: 120, moduleBytes: 200, tenantBytes: 260 };

  /** What a listing of the whole store holds past a limit, if anything. */
  async function passed(raw: ModuleStateStore): Promise<string[]> {
    const found: string[] = [];
    const byModule = new Map<string, number>();
    let tenant = 0;
    for (const where of STATES) {
      const truth = usageOf(await listing(raw, where));
      if (truth.keys > limits.stateKeys || truth.bytes > limits.stateBytes) found.push(`state ${where.stateId}/${where.module} holds ${JSON.stringify(truth)}`);
      byModule.set(where.module, (byModule.get(where.module) ?? 0) + truth.bytes);
      tenant += truth.bytes;
    }
    for (const [module, bytes] of byModule) if (bytes > limits.moduleBytes) found.push(`module ${module} holds ${bytes}`);
    if (tenant > limits.tenantBytes) found.push(`tenant holds ${tenant}`);
    return found;
  }

  it.each([1, 2, 3, 4, 5])('seed %i: every count equals a listing, and no limit was passed at any point', async (seed) => {
    const raw = memoryModuleState();
    const random = seeded(seed);
    const overLimit: string[] = [];
    const process = () =>
      limitedModuleState(
        otherProcess(raw, async () => {
          for (let waits = Math.floor(random() * 4); waits > 0; waits -= 1) await turn();
          overLimit.push(...(await passed(raw)));
        }),
        { limits, random },
      );
    const processes = [process(), process(), process()];
    const keys = ['a', 'b', 'c', 'd', 'e'];
    const values = ['1', '"abc"', '{"a":1}', '{ "a": 1 }', JSON.stringify('x'.repeat(30))];
    const unexpected: string[] = [];
    const work = processes.map(async (store) => {
      for (let step = 0; step < 120; step += 1) {
        const where = STATES[Math.floor(random() * STATES.length)];
        const key = keys[Math.floor(random() * keys.length)];
        const value = values[Math.floor(random() * values.length)];
        const pick = random();
        const done =
          pick < 0.45
            ? store.set(where, key, value)
            : pick < 0.7
              ? store.delete(where, key)
              : pick < 0.95
                ? store.compareAndSet(where, { key, expected: random() < 0.5 ? undefined : values[Math.floor(random() * values.length)], value })
                : store.deleteState(where);
        await done.catch((error: unknown) => {
          const text = error instanceof Error ? error.message : String(error);
          if (!text.includes('would hold')) unexpected.push(text);
        });
      }
    });
    await Promise.all(work);
    expect(unexpected).toEqual([]);
    expect(overLimit).toEqual([]);
    expect(await passed(raw)).toEqual([]);
    expect(await differences(raw, STATES)).toEqual([]);
  });
});

describe('the paper attack on the design, each interleaving', () => {
  it('a remove that throws unapplied while another process removes the same key lowers the counts once', async () => {
    const raw = memoryModuleState();
    const failing = wrap(
      otherProcess(raw, (reached) => {
        if (isRemoval(reached)) throw new Error('the remove did not reach the store');
      }),
    );
    const other = wrap(otherProcess(raw));
    const w = at('s');
    await other.set(w, 'keep', '"held"');
    await other.set(w, 'k', '"gone"');
    const settled = await Promise.allSettled([failing.delete(w, 'k'), other.delete(w, 'k')]);
    expect(settled.map((outcome) => outcome.status)).toEqual(['rejected', 'fulfilled']);
    expect(await listing(raw, w)).toEqual([{ key: 'keep', value: '"held"' }]);
    expect(await differences(raw, [w])).toEqual([]);
  });

  it('a value write that throws but lands later leaves the counts at what the store holds, never below', async () => {
    const raw = memoryModuleState();
    const landing = gate();
    let lands: Promise<boolean> | undefined;
    const store = wrap({
      ...otherProcess(raw),
      compareAndSet: async (where, swap) => {
        if (where.stateId === '' || swap.key !== 'k') return raw.compareAndSet(where, swap);
        // The request went out; its answer was lost, and it reaches the store after the kit has moved on.
        lands = landing.wait().then(() => raw.compareAndSet(where, swap));
        throw new Error('the connection dropped');
      },
    });
    const w = at('s');
    await expect(store.set(w, 'k', '"late"')).rejects.toThrow('the connection dropped');
    expect(await differences(raw, [w], 'never below')).toEqual([]);
    expect(await counted(raw, w)).toEqual({ keys: 1, bytes: 7 });
    landing.open();
    expect(await lands).toBe(true);
    expect(await differences(raw, [w])).toEqual([]);
  });

  it('a value write that throws and never lands leaves the counts high by exactly that write', async () => {
    const raw = memoryModuleState();
    const store = wrap({
      ...otherProcess(raw),
      compareAndSet: async (where, swap) => {
        if (where.stateId !== '' && swap.key === 'k') throw new Error('the store went away');
        return raw.compareAndSet(where, swap);
      },
    });
    const w = at('s');
    await store.set(w, 'kept', '1');
    await expect(store.set(w, 'k', '"never"')).rejects.toThrow('the store went away');
    expect(await counted(raw, w)).toEqual({ keys: 2, bytes: 5 + 8 });
    expect(await totals(raw)).toEqual({ module: 5 + 8, tenant: 5 + 8 });
  });

  it('deleteState that dies after most of its keys leaves the counts high by at most the page it was removing', async () => {
    const raw = memoryModuleState();
    const w = at('s');
    const big = JSON.stringify('x'.repeat(262_000));
    const writer = wrap(otherProcess(raw));
    for (let i = 0; i < 10; i += 1) await writer.set(w, `k${i}`, big);
    let removals = 0;
    let dead = false;
    const dying = wrap(
      otherProcess(raw, (reached) => {
        if (dead) throw new Error('the process died');
        if (isRemoval(reached) && ++removals === 7) {
          dead = true;
          throw new Error('the process died');
        }
      }),
    );
    await expect(dying.deleteState(w)).rejects.toThrow('the process died');
    expect(await differences(raw, [w], 'never below')).toEqual([]);
    const truth = usageOf(await listing(raw, w));
    const count = await counted(raw, w);
    expect(truth.keys).toBe(4);
    expect(count.bytes - truth.bytes).toBeLessThanOrEqual(PAGE_BYTES);
    expect((await totals(raw)).tenant - truth.bytes).toBeLessThanOrEqual(PAGE_BYTES);
    // Another process finishes the delete; the page the dead one removed stays counted, never below.
    await writer.deleteModuleState({ tenant: TENANT, module: MODULE });
    expect(await listing(raw, w)).toEqual([]);
    expect((await counted(raw, w)).bytes).toBeLessThanOrEqual(PAGE_BYTES);
  });

  it('a listing that loses keys to another process deleting during it is repeated until it comes back empty', async () => {
    const raw = memoryModuleState();
    const w = at('s');
    const writer = wrap(otherProcess(raw));
    const big = JSON.stringify('x'.repeat(262_000));
    for (let i = 0; i < 12; i += 1) await writer.set(w, `k${i}`, big);
    // A store whose cursor is a count of entries already passed, as an OFFSET query's is.
    const offsetStore = (): ModuleStateStore => ({
      ...otherProcess(raw),
      entries: async (where, prefix, after) => {
        const all = (await listing(raw, where)).filter((entry) => entry.key.startsWith(prefix));
        const from = after === undefined ? 0 : Number(after);
        const page: typeof all = [];
        let bytes = 0;
        for (const entry of all.slice(from)) {
          const size = utf8Bytes(entry.key) + utf8Bytes(entry.value);
          if (page.length > 0 && bytes + size > PAGE_BYTES) return { entries: page, next: String(from + page.length) };
          page.push(entry);
          bytes += size;
        }
        return { entries: page, next: undefined };
      },
    });
    const other = wrap(otherProcess(raw));
    let listings = 0;
    const deleting = wrap({
      ...offsetStore(),
      entries: async (where, prefix, after) => {
        listings += 1;
        // Before the second page, another process deletes four keys the first page held.
        if (listings === 2) for (const key of ['k0', 'k1', 'k2', 'k3']) await other.delete(w, key);
        return offsetStore().entries(where, prefix, after);
      },
    });
    await deleting.deleteState(w);
    expect(await listing(raw, w)).toEqual([]);
    expect(await differences(raw, [w])).toEqual([]);
    expect(await raw.get(countsAt, `state:${JSON.stringify(['s', MODULE])}`)).toBeUndefined();
  });

  it('a key the store could not hold is refused before it is counted', async () => {
    const raw = memoryModuleState();
    // As a Postgres text column refuses U+0000.
    const store = wrap({
      ...otherProcess(raw),
      compareAndSet: async (where, swap) => {
        if (swap.key.includes('\u0000')) throw new Error('invalid byte sequence for encoding "UTF8": 0x00');
        return raw.compareAndSet(where, swap);
      },
    });
    const w = at('s');
    for (let i = 0; i < 3; i += 1) {
      await expect(store.set(w, `a\u0000b${i}`, '1')).rejects.toThrow('a module state key may not hold U+0000 or a lone surrogate');
    }
    await expect(store.set(w, 'a\ud800', '1')).rejects.toThrow('a module state key may not hold U+0000 or a lone surrogate');
    await expect(store.compareAndSet(w, { key: 'a\u0000', expected: undefined, value: '1' })).rejects.toThrow('may not hold U+0000');
    expect(await listing(raw, countsAt)).toEqual([]);
    await store.set(w, 'a😀', '1');
    expect(await differences(raw, [w])).toEqual([]);
  });

  it('a module compareAndSet compares, sizes and swaps from one read, so another process writing between loses nothing', async () => {
    const raw = memoryModuleState();
    const other = wrap(otherProcess(raw));
    const w = at('s');
    await other.set(w, 'k', '1');
    let read = false;
    let interrupted = false;
    const reading = wrap(
      otherProcess(raw, async (reached) => {
        // Just after the first read of `k` answers, before the kit's next store call, another process writes a value the module did not expect.
        if (read && !interrupted) {
          interrupted = true;
          await other.set(w, 'k', '"other"');
        }
        if (reached.call === 'get' && reached.at.stateId !== '' && reached.key === 'k') read = true;
      }),
    );
    expect(await reading.compareAndSet(w, { key: 'k', expected: '1', value: '"mine, much longer"' })).toBe(false);
    expect(interrupted).toBe(true);
    expect(await raw.get(w, 'k')).toBe('"other"');
    expect(await differences(raw, [w])).toEqual([]);
  });

  it('pauses a random time between tries of a count', async () => {
    const raw = memoryModuleState();
    const draws: number[] = [];
    let lost = false;
    const store = limitedModuleState(
      {
        ...otherProcess(raw),
        compareAndSet: async (where, swap) => {
          if (where.stateId === '' && swap.key === 'tenant' && !lost) {
            lost = true;
            return false;
          }
          return raw.compareAndSet(where, swap);
        },
      },
      {
        random: () => {
          draws.push(1);
          return 0;
        },
      },
    );
    await store.set(at('s'), 'k', '1');
    expect(draws.length).toBe(1);
    expect(await differences(raw, [at('s')])).toEqual([]);
  });
});

describe('deleteState caps', () => {
  it('gives up on a key that changes every time it is removed, and keeps the count key', async () => {
    const raw = memoryModuleState();
    const w = at('s');
    await wrap(otherProcess(raw)).set(w, 'k', '1');
    let spelling = 0;
    const churning = wrap({
      ...otherProcess(raw),
      compareAndSet: async (where, swap) => {
        if (where.stateId !== '' && swap.value === undefined) {
          // Another process rewrites the key just before each removal.
          spelling += 1;
          await raw.compareAndSet(where, { key: swap.key, expected: await raw.get(where, swap.key), value: String(spelling % 2) });
        }
        return raw.compareAndSet(where, swap);
      },
    });
    await expect(churning.deleteState(w)).rejects.toThrow(DELETE_KEY_GAVE_UP);
    expect(await raw.get(countsAt, `state:${JSON.stringify(['s', MODULE])}`)).toBeDefined();
    expect(await differences(raw, [w])).toEqual([]);
  });

  it('gives up when every listing finds a new key, and keeps the count key', async () => {
    const raw = memoryModuleState();
    const w = at('s');
    const writer = wrap(otherProcess(raw));
    await writer.set(w, 'k', '1');
    let written = 0;
    const deleting = wrap({
      ...otherProcess(raw),
      entries: async (where, prefix, after) => {
        const page = await raw.entries(where, prefix, after);
        if (where.stateId !== '') await writer.set(w, `new/${(written += 1)}`, '1');
        return page;
      },
    });
    await expect(deleting.deleteState(w)).rejects.toThrow(DELETE_ROUNDS_GAVE_UP);
    expect(await raw.get(countsAt, `state:${JSON.stringify(['s', MODULE])}`)).toBeDefined();
    expect(await differences(raw, [w])).toEqual([]);
    await writer.deleteState(w);
    expect(await differences(raw, [w])).toEqual([]);
  });
});
