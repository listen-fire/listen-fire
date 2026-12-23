// What module-runtime's published types name from its peers must be in the oldest release its ranges admit: beside
// contracts without the budget's shape, a product's type check of the step call fails.

import * as fs from 'node:fs';
import * as path from 'node:path';

const manifest: { peerDependencies?: Record<string, string> } = JSON.parse(fs.readFileSync(path.resolve(__dirname, '../package.json'), 'utf8'));

test("module-runtime runs beside contracts that have the step call budget's shape (WireBudgetShape)", () => {
  expect(manifest.peerDependencies?.['@listen-fire/engine-contracts']).toBe('>=0.18.1 <1.0.0');
});
