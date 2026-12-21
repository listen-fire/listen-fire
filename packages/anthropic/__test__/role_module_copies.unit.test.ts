// A role module's folder must stand alone, so it holds its own copy of what it reads from this
// package (a package's JSON is not in its published exports). Each copy is only a subset of the
// source: this test fails the moment a copy and its source differ.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { z } from 'zod';

const repository = join(__dirname, '../../..');
const readJson = (path: string): unknown => JSON.parse(readFileSync(join(repository, path), 'utf8'));

const Behaviour = z.record(z.string(), z.unknown());
const Prices = z.object({ unit: z.string(), prices: z.record(z.string(), z.unknown()) });
const CostCases = z.object({ about: z.string(), cases: z.array(z.unknown()) });

/** Which provider's prices each role module reads, and what else it copies. */
const MODULES: ReadonlyArray<{ folder: string; provider: string; costCases: boolean }> = [
  { folder: 'models-anthropic', provider: 'anthropic', costCases: true },
  { folder: 'models-gemini', provider: 'gemini', costCases: false },
  { folder: 'models-openai', provider: 'openai', costCases: false },
  { folder: 'ocr-gemini', provider: 'gemini', costCases: false },
];

describe.each(MODULES)('role-modules/$folder', ({ folder, provider, costCases }) => {
  const copy = (name: string) => `role-modules/${folder}/${name}`;

  test('behaviour.json holds only fields of packages/anthropic/behaviour.json, with the same values', () => {
    const { copiedFrom: _note, ...mine } = Behaviour.parse(readJson(copy('behaviour.json')));
    const source = Behaviour.parse(readJson('packages/anthropic/behaviour.json'));
    expect(Object.keys(mine).length).toBeGreaterThan(0);
    for (const [field, value] of Object.entries(mine)) expect({ field, value }).toEqual({ field, value: source[field] });
  });

  test(`prices.json is exactly the ${provider}/ prices of packages/anthropic/prices.json`, () => {
    const mine = Prices.parse(readJson(copy('prices.json')));
    const source = Prices.parse(readJson('packages/anthropic/prices.json'));
    expect(mine.unit).toBe(source.unit);
    expect(mine.prices).toEqual(Object.fromEntries(Object.entries(source.prices).filter(([key]) => key.startsWith(`${provider}/`))));
  });

  (costCases ? test : test.skip)('__test__/cost_cases.json is packages/anthropic/fixtures/cost_cases.json', () => {
    expect(CostCases.parse(readJson(copy('__test__/cost_cases.json')))).toEqual(CostCases.parse(readJson('packages/anthropic/fixtures/cost_cases.json')));
  });
});
