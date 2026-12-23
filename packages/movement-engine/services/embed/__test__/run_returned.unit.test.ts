// What `runMovement` answers with when the caller asks for what the function
// returned (`readsReturned`): the plain form of it, and nothing for a
// function that returned nothing or parked. A run that does not ask is asked
// nothing of it. A pure function writes no run row and wakes nothing.

import { LANGUAGE_VERSION, mockCatalogSnapshot } from 'movement-lang';

import { tenantIdOf } from 'engine-contracts';
import type { EngineHost } from '../../movement_engine/host';
import { runSegmentInRust } from '../../movement_engine/rust_engine';
import { makeFakeParkSink } from '../../movement_engine/test_host';
import { TEAM as SCRIPTED_TEAM, hostWith, scriptedEngine } from '../../movement_engine/__test__/scripted_engine';
import { argumentOf, runMovement, type RunMovementInput } from '../../../public/movement-engine';
import { inProcessHost } from '../in_process_host';

const TEAM = tenantIdOf('00000000-0000-0000-0000-0000000000a1');
const FIRED_AT = '2026-12-23T10:00:00.000Z';

const EVENT = { pipelineInputId: 'embed-run', adapterType: 'manual', triggerType: 'webhook', payload: {} } as const;

// Every run here asks for what its function returned, unless `extra` says otherwise.
async function run(source: string, host: EngineHost = inProcessHost(), extra: Partial<RunMovementInput> = {}) {
  return runMovement({
    readsReturned: true,
    source,
    // The function is the entry; no arrival started it.
    event: EVENT,
    teamId: TEAM,
    catalog: mockCatalogSnapshot({}),
    host,
    firedAt: FIRED_AT,
    args: [],
    languageVersion: LANGUAGE_VERSION,
    ...extra,
  });
}

const fn = (body: string, returns = '') => `export function go()${returns} {\n${body}\n}\n`;

describe('runMovement returned', () => {
  it('returns a boolean, a number, text and null as themselves', async () => {
    expect((await run(fn('return true'))).returned).toBe(true);
    expect((await run(fn('return 42'))).returned).toBe(42);
    expect((await run(fn('return "hi"'))).returned).toBe('hi');
    const none = await run(fn('return null'));
    expect(none.returned).toBeNull();
    expect('returned' in none).toBe(true);
  });

  it('returns a date as its text', async () => {
    expect((await run(fn('return Date.today("Europe/London")'))).returned).toBe('2026-12-23');
  });

  it('returns a record as an object of its fields, in order', async () => {
    const result = await run(fn('return { b: 1, a: "x" }'));
    expect(result.returned).toEqual({ b: 1, a: 'x' });
    expect(Object.keys(result.returned as object)).toEqual(['b', 'a']);
  });

  it('returns a list as an array', async () => {
    expect((await run(fn('return [1, "x", { n: 2 }]'))).returned).toEqual([1, 'x', { n: 2 }]);
  });

  it('refuses a readsReturned that is neither true nor false, by name', async () => {
    for (const readsReturned of [1, 'yes', null, {}]) {
      await expect(run(fn('return 42'), inProcessHost(), { readsReturned } as unknown as Partial<RunMovementInput>)).rejects.toThrow(/readsReturned must be true or false/);
    }
  });

  it('a run that does not ask has neither member', async () => {
    const result = await run(fn('return 42'), inProcessHost(), { readsReturned: undefined });
    expect('returned' in result).toBe(false);
    expect('returnedUnwritable' in result).toBe(false);
    // Nor does its request to the engine ask: no `recordsReturned`, no `maxReturnedDepth`.
    for (const readsReturned of [undefined, false]) {
      const served = await hostWith({});
      const { engine, started } = scriptedEngine(() => ({ done: { result: {} } }));
      const input: RunMovementInput = { source: fn('return 42'), event: EVENT, teamId: SCRIPTED_TEAM, catalog: mockCatalogSnapshot({}), host: served.host, ...(readsReturned !== undefined ? { readsReturned } : {}) };
      await runSegmentInRust({ input, context: served.context }, engine).catch(() => undefined);
      expect(started).toHaveLength(1);
      expect(started[0]).not.toHaveProperty('recordsReturned');
      expect(started[0]).not.toHaveProperty('maxReturnedDepth');
    }
    // A run that asks sends both.
    const served = await hostWith({});
    const { engine, started } = scriptedEngine(() => ({ done: { result: {} } }));
    const input: RunMovementInput = { source: fn('return 42'), event: EVENT, teamId: SCRIPTED_TEAM, catalog: mockCatalogSnapshot({}), host: served.host, readsReturned: true };
    await runSegmentInRust({ input, context: served.context }, engine).catch(() => undefined);
    expect(started[0]).toMatchObject({ recordsReturned: true, maxReturnedDepth: 128 });
  });

  it('a value larger than the result may be is unwritable and the run completes', async () => {
    const big = fn(`return [${Array(50).fill(`"${'x'.repeat(40)}"`).join(', ')}]`);
    expect(((await run(big)).returned as unknown[]).length).toBe(50);
    const result = await run(big, inProcessHost(), { limits: { maxResultBytes: 1000 } });
    expect('returned' in result).toBe(false);
    expect(result.returnedUnwritable).toBe('a value that makes the result larger than its limit of 1000 bytes can not be handed to the host');
    expect(result.movementName).toBe('go');
  });

  it(
    'a value that shares its members is not expanded',
    async () => {
      // 40 levels of `x = [x, x]`: 2^40 members written out, a few dozen in memory.
      const result = await run(fn(`x = reduce([${Array(40).fill('1').join(',')}], (acc, i) => { return [acc, acc] }, [1])\nreturn x`));
      expect('returned' in result).toBe(false);
      expect(result.returnedUnwritable).toBe('a value that makes the result larger than its limit of 67108864 bytes can not be handed to the host');
    },
    10_000,
  );

  it('has no returned member for a function that returns nothing', async () => {
    const result = await run(fn('x = 1'));
    expect('returned' in result).toBe(false);
    expect('returnedUnwritable' in result).toBe(false);
  });

  // The depth is counted by walking in a loop: a recursive walk would run out of stack on a deep value.
  const depthOf = (value: unknown): number => {
    let levels = 0;
    let at: unknown = value;
    while (typeof at === 'object' && at !== null) {
      const inner: unknown = Array.isArray(at) ? at[0] : Object.values(at)[0];
      if (inner === undefined) break;
      levels += 1;
      at = inner;
    }
    return levels;
  };

  // Nested `levels` deep: the seed is an empty list, so each wrap puts it one level further in.
  const nested = (levels: number, wrap: string): string =>
    fn(`x = reduce([${Array(levels).fill('1').join(',')}], (acc, i) => { return ${wrap} }, [])\nreturn x`);

  const WRAPS = ['{ v: acc }', '[acc]', 'i == 1 ? [acc] : { v: acc }'];

  it('returns a value nested as deep as the asker takes it, by default 128 levels', async () => {
    for (const wrap of WRAPS) {
      const result = await run(nested(128, wrap));
      expect('returnedUnwritable' in result).toBe(false);
      expect(depthOf(result.returned)).toBe(128);
    }
  });

  it('says why when the value is nested past what the asker takes', async () => {
    const result = await run(nested(129, '{ v: acc }'));
    expect('returned' in result).toBe(false);
    expect(result.returnedUnwritable).toBe('a value nested more than 128 levels deep can not be handed to the host');
    const { returnedUnwritable: _, ...rest } = result;
    const { returned: __, ...finished } = await run(fn('return 1'));
    expect(rest).toEqual(finished);
  });

  describe('with MOVEMENT_MAX_RETURNED_DEPTH set', () => {
    const before = process.env.MOVEMENT_MAX_RETURNED_DEPTH;
    afterEach(() => {
      if (before === undefined) delete process.env.MOVEMENT_MAX_RETURNED_DEPTH;
      else process.env.MOVEMENT_MAX_RETURNED_DEPTH = before;
    });

    it('takes a value as deep as 500 levels, a map, a list and a mix', async () => {
      process.env.MOVEMENT_MAX_RETURNED_DEPTH = '500';
      for (const wrap of WRAPS) {
        const result = await run(nested(500, wrap));
        expect('returnedUnwritable' in result).toBe(false);
        expect(depthOf(result.returned)).toBe(500);
      }
      const past = await run(nested(501, '{ v: acc }'));
      expect(past.returnedUnwritable).toBe('a value nested more than 500 levels deep can not be handed to the host');
    });

    it('refuses a setting that is above 500, zero, negative or not a number, before any run', async () => {
      const host = inProcessHost();
      const opened = jest.spyOn(host.segment, 'open');
      const closed = jest.spyOn(host.segment, 'close');
      for (const [raw, said] of [
        ['501', 'MOVEMENT_MAX_RETURNED_DEPTH="501" is more than 500, the largest it can be set to'],
        ['0', 'MOVEMENT_MAX_RETURNED_DEPTH="0" is not a positive whole number'],
        ['-1', 'MOVEMENT_MAX_RETURNED_DEPTH="-1" is not a positive whole number'],
        ['abc', 'MOVEMENT_MAX_RETURNED_DEPTH="abc" is not a positive whole number'],
      ]) {
        process.env.MOVEMENT_MAX_RETURNED_DEPTH = raw;
        await expect(run(fn('return 1'), host)).rejects.toThrow(said);
      }
      // The run's room opens before its input is read, and is closed again when the input is refused.
      expect(closed).toHaveBeenCalledTimes(opened.mock.calls.length);
    });
  });

  it('has no returned member for a function that parks', async () => {
    const { sink } = makeFakeParkSink();
    const result = await run(fn('await sleep(1d)'), inProcessHost({ park: { sink } }));
    expect(result.parked).toBe(true);
    expect('returned' in result).toBe(false);
    await expect(run(fn('await sleep(1d)'))).rejects.toThrow();
  });

  it('writes no run row', async () => {
    const parkCalls: string[] = [];
    const runCalls: string[] = [];
    const spy = (calls: string[]) =>
      new Proxy(
        {},
        {
          get: (_target, name) => async () => {
            calls.push(String(name));
            return {};
          },
        },
      );
    const host = inProcessHost({
      park: { sink: spy(parkCalls) as never },
      runs: spy(runCalls) as never,
    });
    expect((await run(fn('return 7'), host)).returned).toBe(7);
    expect(parkCalls).toEqual([]);
    expect(runCalls).toEqual([]);
  });

  it('binds plain arguments', async () => {
    const source = 'export function add(a: <number>, b: <text>) {\n  return "${b}${a + 1}"\n}\n';
    const result = await run(source, inProcessHost(), { movementName: 'add', args: [argumentOf(1), argumentOf('n')] });
    expect(result.returned).toBe('n2');
  });

  it("answers the report's check with true", async () => {
    // The call is by position: a call that names every argument in one record is not built.
    const source = [
      'import { `luminance/currency` as convert } from plugins',
      '',
      'export function check(): <boolean> {',
      '  usd = convert(100, "PLN", "USD", Date.today("Europe/London"))',
      '  return usd >= 1000000',
      '}',
      '',
    ].join('\n');
    const catalog = mockCatalogSnapshot({
      plugins: {
        'luminance/currency': {
          args: ['amount', 'base', 'target', 'date'],
          requiredArgs: ['amount', 'base', 'target', 'date'],
          priced: false,
          effects: {},
          pure: true,
          argTypes: { amount: 'number', base: 'text', target: 'text', date: 'date' },
          output: { kind: 'value', type: 'number' },
        },
      },
    });
    const invoked: unknown[] = [];
    const host = inProcessHost({
      llm: {
        transforms: {
          invoke: async (input) => {
            invoked.push(input);
            return { data: { value: 2000000 } };
          },
        },
      },
    });
    const result = await run(source, host, { catalog, movementName: 'check' });
    expect(result.returned).toBe(true);
    expect(invoked).toEqual([
      expect.objectContaining({
        plugin: 'luminance/currency',
        config: { amount: 100, base: 'PLN', target: 'USD', date: '2026-12-23' },
      }),
    ]);
  });
});
