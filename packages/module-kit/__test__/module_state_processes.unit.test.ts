// Several processes over one store. Each process is its own store object
// forwarding to one memory store, as two Node processes over one database are.
// The store keeps the counts and checks the limits inside each write, so after
// every case what it counts (read through a probe) equals what it holds.

import { CALL_ENDED, limitedModuleState, memoryModuleState, notEnded, STATE_LIMITS, StateRefusal, utf8Bytes, whileCallLasts } from '../module_state';
import type { LimitedModuleState, ModuleStateStore, StateAt, StateLimits, StateWrite, WriteAnswer } from '../module_state';

const TENANT = 't';
const MODULE = '@probe/prober';
const at = (stateId: string, module = MODULE, tenant = TENANT): StateAt => ({ tenant, stateId, module });
const lowered = (change: Partial<StateLimits>): StateLimits => ({ ...STATE_LIMITS, ...change });
const NO_ROOM: StateLimits = { stateKeys: 0, stateBytes: 0, moduleBytes: 0, tenantBytes: 0 };

interface Reached {
  call: 'get' | 'entries' | 'write' | 'deleteState' | 'deleteModule';
  key: string;
  change?: StateWrite;
}
/** What a process does around each store call: wait, throw, or both. */
type Around = (reached: Reached) => Promise<void> | void;

/** Another process's store object over the same memory store. */
function otherProcess(raw: ModuleStateStore, around: Around = () => undefined): ModuleStateStore {
  return {
    get: async (where, key) => {
      await around({ call: 'get', key });
      return raw.get(where, key);
    },
    entries: async (where, prefix, after) => {
      await around({ call: 'entries', key: prefix });
      return raw.entries(where, prefix, after);
    },
    write: async (where, change) => {
      await around({ call: 'write', key: change.key, change });
      return raw.write(where, change);
    },
    deleteState: async (of) => {
      await around({ call: 'deleteState', key: of.stateId });
      return raw.deleteState(of);
    },
    deleteModule: async (of) => {
      await around({ call: 'deleteModule', key: of.module });
      return raw.deleteModule(of);
    },
  };
}

const wrap = (store: ModuleStateStore, limits: StateLimits = STATE_LIMITS): LimitedModuleState => limitedModuleState(store, { limits });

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

const PROBE_KEY = '\u{1F50E} probe';
const PROBE_BYTES = utf8Bytes(PROBE_KEY) + 1;

/** What the store counts for a state: a write of a fresh key with no room is refused, and says what the state would hold. */
async function counted(raw: ModuleStateStore, where: StateAt): Promise<{ keys: number; bytes: number }> {
  const answer = await raw.write(where, { key: PROBE_KEY, value: '0', only: undefined, limits: NO_ROOM, ended: notEnded });
  if (answer.kind !== 'refused' || answer.limit !== 'state') throw new Error(`the probe was answered ${JSON.stringify(answer)}`);
  return { keys: answer.keys - 1, bytes: answer.bytes - PROBE_BYTES };
}

/** Each state's count equals a listing; answers what differs. */
async function differences(raw: ModuleStateStore, states: StateAt[]): Promise<string[]> {
  const found: string[] = [];
  for (const where of states) {
    const truth = usageOf(await listing(raw, where));
    const count = await counted(raw, where);
    if (count.keys !== truth.keys || count.bytes !== truth.bytes) found.push(`state ${where.stateId}/${where.module} counts ${JSON.stringify(count)}, holds ${JSON.stringify(truth)}`);
  }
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
  it('the write lands after the delete: kept under the old id, counted, and deleting the module removes it', async () => {
    const raw = memoryModuleState();
    const late = gate();
    const runProcess = wrap(otherProcess(raw, (reached) => (reached.call === 'write' && reached.key === 'late' ? late.wait() : undefined)));
    const hostProcess = wrap(otherProcess(raw));
    const w = at('old');
    await hostProcess.set(w, 'first', '"1"');
    const write = runProcess.set(w, 'late', '"written by a run in flight"');
    await late.arrived;
    expect(await hostProcess.deleteState({ tenant: TENANT, stateId: 'old' })).toEqual({ keys: 1 });
    late.open();
    await write;
    expect(await listing(raw, w)).toEqual([{ key: 'late', value: '"written by a run in flight"' }]);
    expect(await differences(raw, [w])).toEqual([]);
    expect(await hostProcess.deleteModuleState({ tenant: TENANT, module: MODULE })).toEqual({ keys: 1, states: 1 });
    expect(await listing(raw, w)).toEqual([]);
    expect(await differences(raw, [w])).toEqual([]);
  });

  it('the write lands before the delete: the delete removes it', async () => {
    const raw = memoryModuleState();
    const hostProcess = wrap(otherProcess(raw));
    const runProcess = wrap(otherProcess(raw));
    const w = at('old');
    await runProcess.set(w, 'late', '"written by a run in flight"');
    expect(await hostProcess.deleteState({ tenant: TENANT, stateId: 'old' })).toEqual({ keys: 1 });
    expect(await listing(raw, w)).toEqual([]);
    expect(await differences(raw, [w])).toEqual([]);
  });
});

describe('I1: counts across processes', () => {
  it('low: two processes deleting one key lower the count once, so the sixth key is refused after 20 rounds', async () => {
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

  it('two spellings of one value written from two processes: in turn every swap lands; at once one may lose, never both', async () => {
    const raw = memoryModuleState();
    const random = seeded(7);
    const shuffled: Around = async () => {
      for (let waits = Math.floor(random() * 3); waits > 0; waits -= 1) await turn();
    };
    const p1 = wrap(otherProcess(raw, shuffled));
    const p2 = wrap(otherProcess(raw, shuffled));
    const w = at('s');
    await p1.set(w, 'k', '{"a":1}');
    for (let i = 0; i < 25; i += 1) {
      expect(await p1.compareAndSet(w, { key: 'k', expected: '{"a":1}', value: '{ "a": 1 }' })).toBe(true);
      expect(await p2.compareAndSet(w, { key: 'k', expected: '{ "a": 1 }', value: '{"a":1}' })).toBe(true);
    }
    for (let i = 0; i < 50; i += 1) {
      const answers = await Promise.all([
        p1.compareAndSet(w, { key: 'k', expected: '{"a":1}', value: '{ "a": 1 }' }),
        p2.compareAndSet(w, { key: 'k', expected: '{ "a": 1 }', value: '{"a":1}' }),
      ]);
      expect(answers).toContain(true);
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
      wrap(
        otherProcess(raw, async () => {
          for (let waits = Math.floor(random() * 4); waits > 0; waits -= 1) await turn();
          overLimit.push(...(await passed(raw)));
        }),
        limits,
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
                : store.deleteState({ tenant: TENANT, stateId: where.stateId });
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

describe('the attacks on the code and on the design, each interleaving', () => {
  it('a write the store threw on that lands later is counted as it lands, and nothing is left to give back', async () => {
    const raw = memoryModuleState();
    const landing = gate();
    let lands: Promise<WriteAnswer> | undefined;
    const store = wrap({
      ...otherProcess(raw),
      write: async (where, change) => {
        if (change.key !== 'k') return raw.write(where, change);
        // The request went out; its answer was lost, and it reaches the store after the kit has moved on.
        lands = landing.wait().then(() => raw.write(where, change));
        throw new Error('the connection dropped');
      },
    });
    const w = at('s');
    await expect(store.set(w, 'k', '"late"')).rejects.toThrow('the connection dropped');
    expect(await differences(raw, [w])).toEqual([]);
    expect(await counted(raw, w)).toEqual({ keys: 0, bytes: 0 });
    landing.open();
    expect(await lands).toEqual({ kind: 'written' });
    expect(await differences(raw, [w])).toEqual([]);
    expect(await counted(raw, w)).toEqual({ keys: 1, bytes: 7 });
  });

  it('a key, prefix, cursor or expected text the store could not hold is answered before the store is called', async () => {
    const raw = memoryModuleState();
    const reached: string[] = [];
    const store = wrap(otherProcess(raw, (call) => void reached.push(call.call)));
    const w = at('s');
    for (const key of ['a\u0000b', 'a\ud800', '\udc00b', 'x\ud800\ud800']) {
      await expect(store.set(w, key, '1')).rejects.toThrow('a module state key may not hold U+0000 or a lone surrogate');
      await expect(store.get(w, key)).rejects.toThrow('a module state key may not hold U+0000 or a lone surrogate');
      await expect(store.delete(w, key)).rejects.toThrow('a module state key may not hold U+0000 or a lone surrogate');
      await expect(store.compareAndSet(w, { key, expected: undefined, value: '1' })).rejects.toThrow('may not hold U+0000');
    }
    expect(await store.entries(w, 'a\u0000', undefined)).toEqual({ entries: [], next: undefined });
    expect(await store.entries(w, '\ud800', undefined)).toEqual({ entries: [], next: undefined });
    for (const cursor of ['1\u0000', '\ud800', '5 ', '0x10']) await expect(store.entries(w, '', cursor)).rejects.toThrow(`"${cursor}" is not a cursor this module state gave`);
    expect(await store.compareAndSet(w, { key: 'k', expected: '"a\u0000"', value: '1' })).toBe(false);
    expect(await store.compareAndSet(w, { key: 'k', expected: '"\ud800"', value: '1' })).toBe(false);
    expect(reached).toEqual([]);
    await store.set(w, 'a😀', '1');
    expect(await differences(raw, [w])).toEqual([]);
  });

  it('a tenant, state id or module the store could not hold is a host mistake, refused before the store is called', async () => {
    const raw = memoryModuleState();
    const reached: string[] = [];
    const store = wrap(otherProcess(raw, (call) => void reached.push(call.call)));
    const long = 'x'.repeat(257);
    for (const where of [at('s', MODULE, long), at(long), at('s', long), at('s\u0000'), at('s', MODULE, '\ud800')]) {
      const thrown = await store.set(where, 'k', '1').catch((error: unknown) => error);
      expect(thrown).toBeInstanceOf(Error);
      expect(thrown).not.toBeInstanceOf(StateRefusal);
    }
    await expect(store.deleteState({ tenant: TENANT, stateId: long })).rejects.toThrow('a module state id is at most 256 bytes; this one is 257');
    await expect(store.deleteModuleState({ tenant: long, module: MODULE })).rejects.toThrow('a module state tenant is at most 256 bytes; this one is 257');
    expect(reached).toEqual([]);
    await store.set(at('x'.repeat(256)), 'k', '1');
  });

  it('a module compareAndSet whose expected text another process respelled lands in one more write', async () => {
    const raw = memoryModuleState();
    const writes: string[] = [];
    const store = wrap(otherProcess(raw, (reached) => void (reached.call === 'write' && writes.push(JSON.stringify(reached.change?.only)))));
    const w = at('s');
    await wrap(raw).set(w, 'k', '{ "a": 1 }');
    expect(await store.compareAndSet(w, { key: 'k', expected: '{"a":1}', value: '2' })).toBe(true);
    expect(writes).toEqual(['{"expected":"{\\"a\\":1}"}', '{"expected":"{ \\"a\\": 1 }"}']);
    expect(await raw.get(w, 'k')).toBe('2');
  });

  it('a module compareAndSet answers false when another process respells the key again between its two writes', async () => {
    const raw = memoryModuleState();
    const other = wrap(raw);
    const w = at('s');
    await other.set(w, 'k', '{ "a": 1 }');
    let writes = 0;
    const store = wrap(
      otherProcess(raw, async (reached) => {
        if (reached.call === 'write' && (writes += 1) === 2) await other.set(w, 'k', '{"a" : 1}');
      }),
    );
    expect(await store.compareAndSet(w, { key: 'k', expected: '{"a":1}', value: '2' })).toBe(false);
    expect(writes).toBe(2);
    expect(await raw.get(w, 'k')).toBe('{"a" : 1}');
  });

  it('a module compareAndSet another process wrote between decides from the store answer, so it loses nothing', async () => {
    const raw = memoryModuleState();
    const other = wrap(otherProcess(raw));
    const w = at('s');
    await other.set(w, 'k', '1');
    let interrupted = false;
    const reading = wrap(
      otherProcess(raw, async (reached) => {
        if (reached.call === 'write' && !interrupted) {
          interrupted = true;
          await other.set(w, 'k', '"other"');
        }
      }),
    );
    expect(await reading.compareAndSet(w, { key: 'k', expected: '1', value: '"mine, much longer"' })).toBe(false);
    expect(interrupted).toBe(true);
    expect(await raw.get(w, 'k')).toBe('"other"');
    expect(await differences(raw, [w])).toEqual([]);
  });

  it('the second write of a compareAndSet is not made once its call has ended (I4 for the retry)', async () => {
    const raw = memoryModuleState();
    const w = at('s');
    await wrap(raw).set(w, 'k', '{ "a": 1 }');
    let ended = false;
    let writes = 0;
    const store = wrap(
      otherProcess(raw, (reached) => {
        // The first write answers `changed` just as the call ends.
        if (reached.call === 'write' && (writes += 1) === 1) ended = true;
      }),
    );
    const answer = whileCallLasts(
      () => ended,
      () => store.compareAndSet(w, { key: 'k', expected: '{"a":1}', value: '"too late"' }),
    );
    await expect(answer).rejects.toThrow(CALL_ENDED);
    expect(writes).toBe(1);
    expect(await raw.get(w, 'k')).toBe('{ "a": 1 }');
  });

  it('no write of any kind starts once its call has ended', async () => {
    const raw = memoryModuleState();
    const reached: string[] = [];
    const store = wrap(otherProcess(raw, (call) => void reached.push(call.call)));
    const w = at('s');
    const ended = () => true;
    for (const write of [
      (): Promise<unknown> => store.set(w, 'k', '1'),
      () => store.delete(w, 'k'),
      () => store.compareAndSet(w, { key: 'k', expected: undefined, value: '1' }),
      () => store.deleteState({ tenant: TENANT, stateId: 's' }),
      () => store.deleteModuleState({ tenant: TENANT, module: MODULE }),
    ]) {
      await expect(whileCallLasts(ended, write)).rejects.toThrow(CALL_ENDED);
    }
    expect(reached).toEqual([]);
  });

  it('a replacement that shrinks a value in a state already over its limit is refused at the state, as Rust refuses it', async () => {
    const raw = memoryModuleState();
    const w = at('s');
    for (const key of ['a', 'b', 'c']) await wrap(raw).set(w, key, '"a longer value"');
    const tight = wrap(raw, lowered({ stateKeys: 2 }));
    await expect(tight.set(w, 'a', '1')).rejects.toThrow("this credential's state for @probe/prober would hold 3 keys and 36 bytes; one state may hold 2 keys and 16777216 bytes");
    // Only the module and tenant totals let a shrink through, and a removal always passes.
    await wrap(raw, lowered({ moduleBytes: 0, tenantBytes: 0 })).set(w, 'a', '1');
    await tight.delete(w, 'b');
    expect(await differences(raw, [w])).toEqual([]);
  });

  it('a page the store answers is held to the prefix, and one past the page limit is a store failure', async () => {
    const raw = memoryModuleState();
    const w = at('s');
    await wrap(raw).set(w, 'p/1', '1');
    await wrap(raw).set(w, 'q/1', '1');
    const loose = wrap({ ...otherProcess(raw), entries: (where, _prefix, after) => raw.entries(where, '', after) });
    expect((await loose.entries(w, 'p/', undefined)).entries).toEqual([{ key: 'p/1', value: '1' }]);
    const big = JSON.stringify('x'.repeat(600_000));
    const oversized = wrap({ ...otherProcess(raw), entries: async () => ({ entries: [{ key: 'a', value: big }, { key: 'b', value: big }], next: undefined }) });
    const thrown = await oversized.entries(w, '', undefined).catch((error: unknown) => error);
    expect(thrown).toBeInstanceOf(Error);
    expect(thrown).not.toBeInstanceOf(StateRefusal);
    expect(String(thrown)).toContain('1200006 bytes');
    const alone = wrap({ ...otherProcess(raw), entries: async () => ({ entries: [{ key: 'a', value: JSON.stringify('x'.repeat(1_100_000)) }], next: '1' }) });
    expect((await alone.entries(w, '', undefined)).entries).toHaveLength(1);
  });
});
