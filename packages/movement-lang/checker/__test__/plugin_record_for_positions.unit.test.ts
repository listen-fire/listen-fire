// The embedding product's own plugin and call: four required inputs, taken by
// position, called with one record. Through the check answer a host reads,
// the call is told so once, with the call written by position in the text and
// no rewrite offered.

import { LANGUAGE_VERSION } from '../../language_version';
import type { CatalogSnapshot } from '../../service/snapshot';
import { checkAnswerInRust } from '../rust_checker';

// Read as a host reads a snapshot it was sent.
const SNAPSHOT: CatalogSnapshot = JSON.parse(JSON.stringify({
  adapters: {},
  credentials: {},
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
}));

const program = (call: string): string =>
  [
    'import { `luminance/currency` as convert } from plugins',
    '',
    'export function check(): <boolean> {',
    `  usd = ${call}`,
    '  return usd >= 1000000',
    '}',
    '',
  ].join('\n');

const FOUR = "'convert' takes 4 arguments";

describe('a record handed where a plugin takes its inputs by position', () => {
  it('is one diagnostic that shows the call by position', () => {
    const answer = checkAnswerInRust(
      program('convert({ amount: 100, base: "PLN", target: "USD", date: Date.today("Europe/London") })'),
      SNAPSHOT,
      { languageVersion: LANGUAGE_VERSION },
    );
    expect(answer.diagnostics).toHaveLength(1);
    const [only] = answer.diagnostics;
    expect(only.severity).toBeUndefined();
    expect(only.code).toBe('MOV_CALL_ARITY');
    expect(only.message).toBe(
      `${FOUR}, got 1, a record — write it by position: convert(100, "PLN", "USD", Date.today("Europe/London"))`,
    );
    expect(only.fix).toBeUndefined();
  });

  it('counts too few arguments as a function does', () => {
    const answer = checkAnswerInRust(program('convert(100, "PLN")'), SNAPSHOT, { languageVersion: LANGUAGE_VERSION });
    expect(answer.diagnostics.map((d) => [d.code, d.severity, d.message])).toEqual([
      ['MOV_CALL_ARITY', undefined, `${FOUR}, got 2`],
      [
        'MOV_CALL_ARG_MISSING',
        undefined,
        "'convert' is missing arguments 'target', 'date' — pass one argument per parameter, in order: convert(amount, base, target, date)",
      ],
    ]);
  });
});
