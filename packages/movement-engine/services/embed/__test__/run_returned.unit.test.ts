// What `runMovement` answers with when the function returned a value: the
// plain form of it, and nothing for a function that returned nothing or
// parked. A pure function writes no run row and wakes nothing.

import { LANGUAGE_VERSION, mockCatalogSnapshot } from 'movement-lang';

import { tenantIdOf } from 'engine-contracts';
import type { EngineHost } from '../../movement_engine/host';
import { makeFakeParkSink } from '../../movement_engine/test_host';
import { argumentOf, runMovement, type RunMovementInput } from '../../../public/movement-engine';
import { inProcessHost } from '../in_process_host';

const TEAM = tenantIdOf('00000000-0000-0000-0000-0000000000a1');
const FIRED_AT = '2026-12-23T10:00:00.000Z';

async function run(source: string, host: EngineHost = inProcessHost(), extra: Partial<RunMovementInput> = {}) {
  return runMovement({
    source,
    // The function is the entry; no arrival started it.
    event: { pipelineInputId: 'embed-run', adapterType: 'manual', triggerType: 'webhook', payload: {} },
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

  it('has no returned member for a function that returns nothing', async () => {
    const result = await run(fn('x = 1'));
    expect('returned' in result).toBe(false);
    expect('returnedUnwritable' in result).toBe(false);
  });

  it('says why when the value is nested too deep', async () => {
    const seeded = Array(3001).fill('1').join(',');
    const result = await run(fn(`x = reduce([${seeded}], (acc, i) => { return { v: acc } }, {})\nreturn x`));
    expect('returned' in result).toBe(false);
    expect(result.returnedUnwritable).toBe('a value nested more than 3000 levels deep can not be handed to the host');
    const { returnedUnwritable: _, ...rest } = result;
    const { returned: __, ...finished } = await run(fn('return 1'));
    expect(rest).toEqual(finished);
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
