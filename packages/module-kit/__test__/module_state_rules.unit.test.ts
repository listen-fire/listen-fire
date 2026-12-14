// The rules the three usage counts hold after every step, whatever store call
// fails: never below a recount (R1), equal to it when nothing fails (R2), and
// no limit passed by two writes at once (R3).

import { limitedModuleState, memoryModuleState, utf8Bytes, STATE_LIMITS } from '../module_state';
import type { LimitedModuleState, ModuleStateStore, StateAt, StateLimits } from '../module_state';

const TENANT = 't1';
const at = (stateId: string, module: string): StateAt => ({ tenant: TENANT, stateId, module });
const countsAt: StateAt = { tenant: TENANT, stateId: '', module: '' };
const STATES = [at('s1', 'M'), at('s2', 'M'), at('s1', 'N'), at('s2', 'N')];

async function allEntries(store: ModuleStateStore, where: StateAt, prefix = '') {
  const found: Array<{ key: string; value: string }> = [];
  for (let after: string | undefined; ; ) {
    const page = await store.entries(where, prefix, after);
    found.push(...page.entries);
    if (page.next === undefined) return found;
    after = page.next;
  }
}

interface Usage {
  keys: number;
  bytes: number;
}

/** What the counts record, and what a recount of the store finds. */
async function survey(raw: ModuleStateStore) {
  const counts = new Map((await allEntries(raw, countsAt)).map((entry) => [entry.key, entry.value]));
  const recordedState = (where: StateAt): Usage => {
    const text = counts.get(`state:${JSON.stringify([where.stateId, where.module])}`);
    return text === undefined ? { keys: 0, bytes: 0 } : JSON.parse(text);
  };
  const states = [];
  for (const where of STATES) {
    const found = await allEntries(raw, where);
    states.push({
      where,
      real: { keys: found.length, bytes: found.reduce((sum, entry) => sum + utf8Bytes(entry.key) + utf8Bytes(entry.value), 0) },
      recorded: recordedState(where),
    });
  }
  const recordedModule = (module: string) => Number(counts.get(`module:${module}`) ?? 0);
  return { states, recordedModule, recordedTenant: Number(counts.get('tenant') ?? 0) };
}

/** Each rule a survey breaks, named so a failing run says which. */
async function brokenRules(raw: ModuleStateStore, exact: boolean): Promise<string[]> {
  const { states, recordedModule, recordedTenant } = await survey(raw);
  const broken: string[] = [];
  const holds = (recorded: number, truth: number) => (exact ? recorded === truth : recorded >= truth);
  for (const { where, real, recorded } of states) {
    if (!holds(recorded.keys, real.keys) || !holds(recorded.bytes, real.bytes)) {
      broken.push(`state ${where.stateId}/${where.module} records ${JSON.stringify(recorded)}, holds ${JSON.stringify(real)}`);
    }
  }
  let modules = 0;
  for (const module of ['M', 'N']) {
    const sum = states.filter((state) => state.where.module === module).reduce((total, state) => total + state.recorded.bytes, 0);
    if (!holds(recordedModule(module), sum)) broken.push(`module ${module} records ${recordedModule(module)}, its states record ${sum}`);
    modules += recordedModule(module);
  }
  if (!holds(recordedTenant, modules)) broken.push(`tenant records ${recordedTenant}, its modules record ${modules}`);
  return broken;
}

type Script = Array<{ name: string; run: (store: LimitedModuleState) => Promise<unknown> }>;

const SCRIPT: Script = [
  { name: 'new key a in s1/M', run: (s) => s.set(at('s1', 'M'), 'a', '"one"') },
  { name: 'new key b in s1/M', run: (s) => s.set(at('s1', 'M'), 'b', '[1,2,3]') },
  { name: 'new key a in s2/M', run: (s) => s.set(at('s2', 'M'), 'a', '"x"') },
  { name: 'new key z in s1/N', run: (s) => s.set(at('s1', 'N'), 'z', '{"k":"v"}') },
  { name: 'a grows', run: (s) => s.set(at('s1', 'M'), 'a', '"one grown longer"') },
  { name: 'a shrinks', run: (s) => s.set(at('s1', 'M'), 'a', '"short"') },
  { name: 'a replaced at the same size', run: (s) => s.set(at('s1', 'M'), 'a', '"SHORT"') },
  { name: 'a in s2/M grows by a compare', run: (s) => s.compareAndSet(at('s2', 'M'), { key: 'a', expected: '"x"', value: '"xyz"' }) },
  { name: 'b deleted', run: (s) => s.delete(at('s1', 'M'), 'b') },
  { name: 'new key q in s2/N', run: (s) => s.set(at('s2', 'N'), 'q', '1') },
  { name: 'deleteState s2/M', run: (s) => s.deleteState(at('s2', 'M')) },
  { name: 'new key c in s1/M', run: (s) => s.set(at('s1', 'M'), 'c', '"after"') },
  { name: 'deleteModuleState N', run: (s) => s.deleteModuleState({ tenant: TENANT, module: 'N' }) },
  { name: 'delete of a missing key', run: (s) => s.delete(at('s1', 'M'), 'missing') },
];

const LOWERED: StateLimits = { stateKeys: 3, stateBytes: 60, moduleBytes: 50, tenantBytes: 80 };

/** Refused by the state's keys, its bytes, the module's share and the tenant's total in turn, each after writes that were counted. */
const REFUSING_SCRIPT: Script = [
  { name: 'new key a in s1/M', run: (s) => s.set(at('s1', 'M'), 'a', '"one"') },
  { name: 'new key b in s1/M', run: (s) => s.set(at('s1', 'M'), 'b', '[1,2,3]') },
  { name: 'new key c in s1/M', run: (s) => s.set(at('s1', 'M'), 'c', '1') },
  { name: 'a fourth key in s1/M passes the state keys', run: (s) => s.set(at('s1', 'M'), 'd', '1') },
  { name: 'a grows past the state bytes', run: (s) => s.set(at('s1', 'M'), 'a', JSON.stringify('x'.repeat(60))) },
  { name: 'new key a in s2/M', run: (s) => s.set(at('s2', 'M'), 'a', '"0123456789012345678901"') },
  { name: 'b in s2/M passes the module share', run: (s) => s.set(at('s2', 'M'), 'b', '"0123456789012345678"') },
  { name: 'z in s1/N passes the tenant total', run: (s) => s.set(at('s1', 'N'), 'z', JSON.stringify('0'.repeat(40))) },
  { name: 'z in s1/N, small', run: (s) => s.set(at('s1', 'N'), 'z', '"ab"') },
  { name: 'a compare that passes the state bytes', run: (s) => s.compareAndSet(at('s1', 'M'), { key: 'c', expected: '1', value: JSON.stringify('y'.repeat(60)) }) },
  { name: 'b deleted', run: (s) => s.delete(at('s1', 'M'), 'b') },
  { name: 'deleteState s2/M', run: (s) => s.deleteState(at('s2', 'M')) },
  { name: 'new key in s2/M, now within the share', run: (s) => s.set(at('s2', 'M'), 'b', '"0123456789012345678"') },
  { name: 'deleteModuleState N', run: (s) => s.deleteModuleState({ tenant: TENANT, module: 'N' }) },
];

type Failure = { kind: 'none' } | { kind: 'throw before' | 'throw after' | 'false 100 times'; at: number };

/** What a count records, as one number: its bytes, and its keys for a state's. */
const held = (count: string): number => {
  const parsed: unknown = JSON.parse(count);
  if (typeof parsed === 'number') return parsed;
  const { keys, bytes } = Object(parsed);
  return Number(keys) + Number(bytes);
};

/** A store that counts its calls and fails as `failure` says. */
function failingStore(raw: ModuleStateStore, failure: Failure) {
  let calls = 0;
  let falsesLeft = 100;
  /** Whether the n-th call (from 1) lowered a count: a give back. */
  const lowered: boolean[] = [];
  const through = async <T>(run: () => Promise<T>, lowers = false): Promise<T> => {
    calls += 1;
    lowered[calls] = lowers;
    if (failure.kind === 'throw before' && calls === failure.at) throw new Error(`call ${calls} failed before`);
    const answer = await run();
    if (failure.kind === 'throw after' && calls === failure.at) throw new Error(`call ${calls} failed after`);
    return answer;
  };
  const store: ModuleStateStore = {
    get: (where, key) => through(() => raw.get(where, key)),
    set: (where, key, value) => through(() => raw.set(where, key, value)),
    delete: (where, key) => through(() => raw.delete(where, key)),
    entries: (where, prefix, after) => through(() => raw.entries(where, prefix, after)),
    compareAndSet: (where, swap) =>
      through(async () => {
        if (failure.kind === 'false 100 times' && calls >= failure.at && falsesLeft > 0) {
          falsesLeft -= 1;
          return false;
        }
        return raw.compareAndSet(where, swap);
      }, where.stateId === '' && swap.expected !== undefined && held(swap.value) < held(swap.expected)),
  };
  return { store, calls: () => calls, gaveBack: (call: number) => lowered[call] === true };
}

/** Runs the script, going on past an operation that throws; answers the rules broken after each step and each error thrown. */
async function runScript(failure: Failure, run: { script: Script; limits?: StateLimits } = { script: SCRIPT }) {
  const raw = memoryModuleState();
  const failing = failingStore(raw, failure);
  const store = limitedModuleState(failing.store, run.limits);
  const broken: string[] = [];
  const errors: string[] = [];
  const byStep = new Map<string, string>();
  const stepOfCall = new Map<number, string>();
  for (const step of run.script) {
    const before = failing.calls();
    const recordCalls = () => {
      for (let call = before + 1; call <= failing.calls(); call += 1) stepOfCall.set(call, step.name);
    };
    await step.run(store).catch((error: unknown) => {
      const text = error instanceof Error ? error.message : String(error);
      errors.push(text);
      byStep.set(step.name, text);
    });
    recordCalls();
    for (const rule of await brokenRules(raw, failure.kind === 'none')) broken.push(`${step.name}: ${rule}`);
  }
  return { broken, errors, byStep, stepOfCall, gaveBack: failing.gaveBack, calls: failing.calls() };
}

const SCRIPTS = [
  { label: 'the plain script', run: { script: SCRIPT } },
  { label: 'the script with lowered limits', run: { script: REFUSING_SCRIPT, limits: LOWERED } },
];

describe('the counts, at every step of a script', () => {
  it.each(SCRIPTS)('equal a recount when no store call fails (R2): $label', async ({ run }) => {
    expect((await runScript({ kind: 'none' }, run)).broken).toEqual([]);
  });

  it('the lowered script is refused at each of the four limits', async () => {
    const { errors, broken } = await runScript({ kind: 'none' }, SCRIPTS[1].run);
    // each refused write was given back: the counts equal a recount after it
    expect(broken).toEqual([]);
    expect(errors.map((text) => text.replace(/\d+/g, 'N'))).toEqual([
      "this credential's state for M would hold N keys and N bytes; one state may hold N keys and N bytes",
      "this credential's state for M would hold N keys and N bytes; one state may hold N keys and N bytes",
      "M would hold N bytes of this tenant's module state; one module may hold N",
      "this tenant's module state would hold N bytes; it may hold N",
      "this credential's state for M would hold N keys and N bytes; one state may hold N keys and N bytes",
    ]);
  });

  describe.each(SCRIPTS)('$label', ({ run }) => {
    it.each(['throw before', 'throw after', 'false 100 times'] as const)(
      'are never below a recount when the k-th store call fails, for every k: %s (R1), and a refusal is never replaced by a failed give back',
      async (kind) => {
        const { calls, byStep: refusals, stepOfCall, gaveBack } = await runScript({ kind: 'none' }, run);
        const broken: string[] = [];
        for (let k = 1; k <= calls; k += 1) {
          const ran = await runScript({ kind, at: k }, run);
          for (const rule of ran.broken) broken.push(`k=${k} ${rule}`);
          for (const text of ran.errors) {
            if (!/^call \d+ failed|^the store never accepted|would hold/.test(text)) broken.push(`k=${k} an error that is neither the injected failure nor a refusal: ${text}`);
          }
          // A failure of a give back after a refusal must leave that refusal as the error.
          const step = stepOfCall.get(k);
          const refusal = step === undefined ? undefined : refusals.get(step);
          if (step !== undefined && refusal !== undefined && gaveBack(k)) {
            const under = ran.byStep.get(step);
            if (under !== refusal) broken.push(`k=${k} step "${step}" was refused "${refusal}" without failures, and answered "${under}" when its give back failed`);
          }
        }
        expect(broken).toEqual([]);
      },
      60_000,
    );
  });
});

/** A store whose every call waits a turn of the event loop, so two writes interleave. */
function yieldingStore(raw: ModuleStateStore): ModuleStateStore {
  const turn = () => new Promise<void>((resolve) => setImmediate(resolve));
  return {
    get: async (where, key) => (await turn(), raw.get(where, key)),
    set: async (where, key, value) => (await turn(), raw.set(where, key, value)),
    delete: async (where, key) => (await turn(), raw.delete(where, key)),
    entries: async (where, prefix, after) => (await turn(), raw.entries(where, prefix, after)),
    compareAndSet: async (where, swap) => (await turn(), raw.compareAndSet(where, swap)),
  };
}

describe('two writes at once that together pass a limit (R3)', () => {
  const lowered = (change: Partial<StateLimits>): StateLimits => ({ ...STATE_LIMITS, ...change });

  it.each([
    { limit: 'module share', limits: lowered({ moduleBytes: 20 }), other: at('s2', 'M'), text: "M would hold 26 bytes of this tenant's module state; one module may hold 20" },
    { limit: 'tenant', limits: lowered({ tenantBytes: 20 }), other: at('s1', 'N'), text: "this tenant's module state would hold 26 bytes; it may hold 20" },
  ])('refuses exactly one past the $limit, and the counts equal a recount', async ({ limits, other, text }) => {
    const raw = memoryModuleState();
    const store = limitedModuleState(yieldingStore(raw), limits);
    const settled = await Promise.allSettled([store.set(at('s1', 'M'), 'k', '"1234567890"'), store.set(other, 'k', '"1234567890"')]);
    const refused = settled.flatMap((outcome) => (outcome.status === 'rejected' ? [String(outcome.reason)] : []));
    expect(refused).toEqual([`Error: ${text}`]);
    expect(await brokenRules(raw, true)).toEqual([]);
  });
});
