// A plugin is called as a function is, so a mistake in its arguments reads,
// through the check answer a host reads, as the same mistake against a
// function of the program: the same code, the same severity and the same
// words, but for the callee's name. The plugin takes one input by position, a
// record with typed members; the function takes one parameter of that type.

import { LANGUAGE_VERSION } from '../../language_version';
import type { CatalogSnapshot } from '../../service/snapshot';
import { checkAnswerInRust } from '../rust_checker';

// Read as a host reads a snapshot it was sent.
const SNAPSHOT: CatalogSnapshot = JSON.parse(JSON.stringify({
  adapters: {},
  credentials: {},
  plugins: {
    'luminance/currency': {
      args: ['input'],
      requiredArgs: ['input'],
      priced: false,
      effects: {},
      pure: true,
      argTypes: { input: { kind: 'dict', of: 'json', shape: { amount: 'number', base: 'text', target: 'text', date: 'date' } } },
      output: { kind: 'value', type: 'number' },
    },
  },
}));

const program = (call: string): string =>
  [
    'import { `luminance/currency` as convert } from plugins',
    '',
    'function conv(input: <{ amount: number, base: text, target: text, date: date }>): <number> {',
    '  return 1',
    '}',
    '',
    'export function check(): <boolean> {',
    `  usd = ${call}`,
    '  return usd >= 1000000',
    '}',
    '',
  ].join('\n');

type Said = { code: string; error: boolean; message: string };

const said = (source: string): Said[] =>
  checkAnswerInRust(source, SNAPSHOT, { languageVersion: LANGUAGE_VERSION }).diagnostics.map((d) => ({
    code: d.code,
    error: d.severity === undefined,
    message: d.message,
  }));

/** What `convert(args)` and `conv(args)` are each told, the function's name swapped for the plugin's. */
const sideBySide = (args: string): { plugin: Said[]; fn: Said[] } => ({
  plugin: said(program(`convert(${args})`)),
  fn: said(program(`conv(${args})`)).map((d) => ({ ...d, message: d.message.split("'conv'").join("'convert'") })),
});

const DATE = 'date: Date.today("Europe/London")';

describe('a plugin call reads as a function call', () => {
  it('a right record checks clean for both', () => {
    const { plugin, fn } = sideBySide(`{ amount: 100, base: "PLN", target: "USD", ${DATE} }`);
    expect(plugin).toEqual([]);
    expect(fn).toEqual([]);
  });

  it('a member of the wrong type reads the same, as an error', () => {
    const { plugin, fn } = sideBySide(`{ amount: "PLN", base: "PLN", target: "USD", ${DATE} }`);
    expect(fn).toEqual([
      {
        code: 'MOV_CALL_ARG_TYPE',
        error: true,
        message: "'convert' expects { amount: number, base: text, target: text, date: date } for 'input' (argument 1), and its key 'amount' takes number, but the value given for it is text",
      },
    ]);
    expect(plugin).toEqual(fn);
  });

  it('a missing member reads the same', () => {
    const { plugin, fn } = sideBySide(`{ amount: 100, base: "PLN", ${DATE} }`);
    expect(fn).toHaveLength(1);
    expect(fn[0]?.message).toMatch(/but this argument is missing the key 'target'$/);
    expect(plugin).toEqual(fn);
  });

  it('an unknown member reads the same', () => {
    const { plugin, fn } = sideBySide(`{ amount: 100, base: "PLN", target: "USD", ${DATE}, rate: 2 }`);
    expect(fn).toHaveLength(1);
    expect(fn[0]?.message).toMatch(/, which has no key 'rate' — did you mean 'date'\?$/);
    expect(plugin).toEqual(fn);
  });

  it('four values by position give the same type error (the count is told apart)', () => {
    const typed = (found: Said[]): Said[] => found.filter((d) => d.code !== 'MOV_THROUGH_BAD_ARG' && d.code !== 'MOV_CALL_ARITY');
    const { plugin, fn } = sideBySide('100, "PLN", "USD", Date.today("Europe/London")');
    expect(typed(fn).map((d) => [d.code, d.error])).toEqual([['MOV_CALL_ARG_TYPE', true]]);
    expect(typed(plugin)).toEqual(typed(fn));
  });
});
