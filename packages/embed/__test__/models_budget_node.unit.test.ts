// A Node product's run puts what the run may still spend on each step's call to a module, as listen-fire does
// (`crates/lf/src/protocol.rs` `request_body`): the module's kit hands that figure on with each model ask, less what
// the call's earlier asks cost, and the door refuses an ask at zero or less without asking the product's models.
// The figure is the step's: a second ask inside the same call carries it less the first ask's cost, and the
// call's envelope is not sent again. The fixture is the plugin listen-fire's own tests build
// (apps/cli/src/__test__/model_asker); its `ask-twice` asks twice inside one call.

import { readFileSync } from 'node:fs';
import path from 'node:path';

import type { HostModelRequestShape } from 'engine-contracts';
import { loadModuleBytes, type HostModels } from 'module-kit/component_host';
import type { ModuleLog } from 'module-kit';

import { createEmbeddedHost, type EmbeddedRunLimits } from '..';

jest.setTimeout(180_000);

const ASKER_WASM = path.resolve(__dirname, '../../../apps/cli/src/__test__/model_asker/asker.wasm');
const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

const TWICE = `import { \`@acme/asker\` as asker } from plugins

function twice(run: <manual-[:Invocations]->>) {
  named = asker.askTwice("Vireo")
  if (named != "one / two") { fail("both asks were not answered") }
}

listen to manual-[:Invocations]-> fire twice
`;

/** The product's models: each ask answered in turn ("one", then "two"), each costing 7 microdollars. */
function sevenEach(): { asked: HostModelRequestShape[]; models: HostModels } {
  const asked: HostModelRequestShape[] = [];
  const replies = ['one', 'two'];
  return {
    asked,
    models: async (request) => {
      asked.push(request);
      return { text: replies[asked.length - 1] ?? 'more', cost: [{ microdollars: 7, label: 'fake/model' }] };
    },
  };
}

async function runTwice(limits: EmbeddedRunLimits) {
  const { asked, models } = sevenEach();
  const asker = await loadModuleBytes(new Uint8Array(readFileSync(ASKER_WASM)), {
    name: 'asker',
    shown: 'asker.wasm',
    reaches: [],
    declared: { package: '@acme/asker', capabilities: ['models'] },
    moduleHost: { models },
  });
  if (asker.kind !== 'plugin') throw new Error(`asker loaded as ${asker.kind}`);
  const host = createEmbeddedHost({ modules: [{ plugin: asker, package: '@acme/asker' }], moduleHost: () => ({ log: SILENT }), limits });
  expect(await host.save('acme', { name: 'twice', source: TWICE })).toEqual({ saved: true, listens: 1 });
  const [ran, ...more] = await host.run('acme', { program: 'twice' });
  expect(more).toEqual([]);
  return { asked, outcome: ran?.outcome };
}

test("an ask past what the step's call carries is refused, the product's models are asked once, and the run parks at its cap", async () => {
  const { asked, outcome } = await runTwice({ costCapMicrodollars: 7 });
  expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: 7 }]);
  // The plugin's call answers the engine the budget's refusal with the first ask's cost; a capped run parks there, as on listen-fire's host.
  expect(outcome).toEqual({ ok: true, parked: true, spentMicrodollars: 7, writes: [] });
});

test('with no cap both asks are answered, each carrying no limit, and the run is charged both', async () => {
  const { asked, outcome } = await runTwice({});
  expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: null }, { remainingMicrodollars: null }]);
  expect(outcome).toMatchObject({ ok: true, spentMicrodollars: 14 });
});

test("the second ask carries the step's figure less the first ask's cost", async () => {
  const { asked, outcome } = await runTwice({ costCapMicrodollars: 100 });
  expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: 100 }, { remainingMicrodollars: 93 }]);
  expect(outcome).toMatchObject({ ok: true, spentMicrodollars: 14 });
});
