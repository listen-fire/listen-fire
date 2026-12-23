// The engine package's own `checkAnswerInRust` (the one docs/embedding.md
// teaches) lists each function with what it may do when asked, and answers
// no list when not: the same option the language package's function takes.

import { LANGUAGE_VERSION, type CatalogSnapshot } from 'movement-lang';

import { checkAnswerInRust } from '../../../public/movement-engine';

// Read as a host reads a snapshot it was sent.
const CATALOG: CatalogSnapshot = JSON.parse(
  JSON.stringify({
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
  }),
);

const SOURCE = [
  'import { `luminance/currency` as convert } from plugins',
  '',
  'export function check(): <boolean> {',
  '    usd = convert(100, "PLN", "USD", Date.today("Europe/London"))',
  '    return usd >= 1000000',
  '}',
  '',
].join('\n');

describe('the engine package check answer, asked for the function list', () => {
  it('answers one entry for the check condition', () => {
    const answer = checkAnswerInRust({ source: SOURCE, catalog: CATALOG, functions: true });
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

  it('answers no list when it is not asked', () => {
    expect(checkAnswerInRust({ source: SOURCE, catalog: CATALOG }).functions).toBeUndefined();
  });

  it('throws for a program that does not check, so no list is read as no functions', () => {
    const cases: Array<[string, string, string]> = [
      ['an error', 'function broken(): <number> {\n  return "text"\n}\n', LANGUAGE_VERSION],
      ['a parse error', 'function ( {\n', LANGUAGE_VERSION],
      ['a refused pin', SOURCE, '99.0.0'],
    ];
    const codes = cases.map(([, source, languageVersion]) => {
      try {
        checkAnswerInRust({ source, catalog: CATALOG, languageVersion, functions: true });
        return 'answered';
      } catch (error: unknown) {
        return error instanceof Error && 'code' in error ? String(error.code) : 'thrown without a code';
      }
    });
    expect(codes).toEqual(['MOVENG_CHECK', 'MOVENG_PARSE', 'MOVENG_LANGUAGE_VERSION']);
  });
});
