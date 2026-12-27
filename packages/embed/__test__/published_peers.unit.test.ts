// What `@listen-fire/embed` calls in its peers must be in the oldest release its ranges admit. The published code is
// CommonJS, so beside an engine without a function embed calls it loads cleanly and then throws "… is not a function"
// at the first call that reaches it; the range is the only place that refuses the pair.

import * as fs from 'node:fs';
import * as path from 'node:path';

const manifest: { peerDependencies?: Record<string, string> } = JSON.parse(fs.readFileSync(path.resolve(__dirname, '../package.json'), 'utf8'));

test("embed runs beside an engine that has the role modules' cost and budget functions (reportRunCostLine, remainingRunBudget, runIdOfSegment, parseJsonReply) and the kept checks and cancel gate it passes a run (KeptChecks, cancellable)", () => {
  expect(manifest.peerDependencies?.['@listen-fire/engine']).toBe('>=0.18.3 <1.0.0');
});

test('embed runs beside contracts that have the budget refusal it answers (BUDGET_SPENT_MESSAGE) and the run input it fills', () => {
  expect(manifest.peerDependencies?.['@listen-fire/engine-contracts']).toBe('>=0.18.3 <1.0.0');
});
