// What the module kit loads from its peers must be in the oldest release its ranges admit: beside contracts without
// a value the kit reads at run time (a schema, a refusal's words), it loads and then fails at the call that reads it.

import * as fs from 'node:fs';
import * as path from 'node:path';

const manifest: { peerDependencies?: Record<string, string> } = JSON.parse(fs.readFileSync(path.resolve(__dirname, '../package.json'), 'utf8'));

test("the kit runs beside contracts that have the models door's priced answer and the budget refusal (HostModelPricedAnswer, BUDGET_SPENT_MESSAGE, BUDGET_SPENT_CODE)", () => {
  expect(manifest.peerDependencies?.['@listen-fire/engine-contracts']).toBe('>=0.18.1 <1.0.0');
});
