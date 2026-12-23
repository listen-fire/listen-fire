// The check answer's list of functions, as a host that embeds the language
// reads it before running a function directly: the embedding product's own
// check condition, which must neither wait nor change anything. What each
// effect is found from is pinned by the Rust tests
// (crates/movement-checker/tests/function_list.rs); this pins the binding.

import { LANGUAGE_VERSION } from '../../language_version';
import type { CatalogSnapshot } from '../../service/snapshot';
import { checkAnswerInRust, functionFactsOf } from '../rust_checker';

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

const SOURCE = [
  'import { `luminance/currency` as convert } from plugins',
  '',
  'export function check(): <boolean> {',
  '    usd = convert(100, "PLN", "USD", Date.today("Europe/London"))',
  '    return usd >= 1000000',
  '}',
  '',
].join('\n');

describe('the function list on the check answer', () => {
  it('lists the check condition as reading the clock and nothing else', () => {
    const answer = checkAnswerInRust(SOURCE, SNAPSHOT, { languageVersion: LANGUAGE_VERSION, functions: true });
    expect(answer.diagnostics.filter((d) => d.severity === undefined)).toEqual([]);
    expect(answer.functions).toEqual([
      {
        name: 'check',
        parameters: [],
        returns: 'boolean',
        exported: true,
        effects: { suspends: false, writes: [], links: [], reads: [], ai: false, now: true, fires: [], complete: true },
      },
    ]);
  });

  it('is absent when not asked for', () => {
    const answer = checkAnswerInRust(SOURCE, SNAPSHOT, { languageVersion: LANGUAGE_VERSION });
    expect('functions' in answer).toBe(false);
  });

  it('refuses an entry that does not read', () => {
    const entry = {
      name: 'check',
      parameters: [{ name: 'a', type: 'text' }],
      exported: false,
      effects: { suspends: false, writes: [], links: [], reads: [], ai: false, now: false, fires: [], complete: true },
    };
    expect(functionFactsOf(entry)).toEqual(entry);
    expect(() => functionFactsOf({ ...entry, effects: { ...entry.effects, complete: 'yes' } })).toThrow(
      'the Rust checker answered a function list that does not read',
    );
    expect(() => functionFactsOf({ ...entry, parameters: [{ name: 'a', type: 3 }] })).toThrow(
      'the Rust checker answered a function list that does not read',
    );
  });
});
