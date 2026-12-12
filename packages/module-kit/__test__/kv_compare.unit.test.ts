// The comparison a kv's compare-and-set makes, as cases: the Rust store of
// listen-fire (crates/lf/src/module_state.rs) reads the same file and must
// answer each case as `sameJsonValue` does.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { sameJsonValue } from '../kv_compare';

interface Case {
  stored?: unknown;
  expected?: unknown;
  same: boolean;
}

const cases: Case[] = JSON.parse(readFileSync(join(__dirname, 'fixtures', 'kv_compare_cases.json'), 'utf8'));

describe('sameJsonValue over the shared cases', () => {
  it.each(cases.map((c) => [JSON.stringify(c), c] as const))('%s', (_label, c) => {
    expect(sameJsonValue(c.stored, c.expected)).toBe(c.same);
  });
});
