// An adapter component asks the product's models through a real run of the Node host, as a plugin does
// (`models_budget_node.unit.test.ts`): each write's call carries the step's figure, the module's kit hands it on
// with each ask less what the call's earlier asks cost, and the door refuses an ask at zero or less in
// listen-fire's words without asking the product's models. Two runs side by side on one instance each carry their
// own figure. The fixture is apps/cli/src/__test__/model_asker/notes.ts, whose write asks twice.

import { readFileSync } from 'node:fs';
import path from 'node:path';

import type { HostModelRequestShape } from 'engine-contracts';
import type { AdapterModuleDefinition, ModuleLog } from 'module-kit';
import { loadModuleBytes, type HostModels } from 'module-kit/component_host';

import { createEmbeddedHost, type EmbeddedRunLimits } from '..';

jest.setTimeout(180_000);

const NOTES_WASM = path.resolve(__dirname, '../../../apps/cli/src/__test__/model_asker/notes.wasm');
const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const BUDGET_SPENT = "this run's cost budget is spent: the priced call was refused before it started";

const writing = (title: string) => `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function write${title}(run: <manual-[:Invocations]->>) {
  write book-[:Note]-> { Title: "${title}" }
}

listen to manual-[:Invocations]-> fire write${title}
`;

/** The product's models: every ask answered after a short wait, at 7 microdollars, what it carried kept by its title. */
function sevenEach(): { asked: HostModelRequestShape[]; models: HostModels } {
  const asked: HostModelRequestShape[] = [];
  return {
    asked,
    models: async (request) => {
      asked.push(request);
      await new Promise((done) => setTimeout(done, 20));
      return { text: 'named', cost: [{ microdollars: 7, label: 'fake/model' }] };
    },
  };
}

/** The loaded component, with what each failed write threw kept, so a test reads the module's own words. */
async function notesKeepingFailures(models: HostModels): Promise<{ notes: AdapterModuleDefinition; failures: string[] }> {
  const loaded = await loadModuleBytes(new Uint8Array(readFileSync(NOTES_WASM)), {
    name: 'notes',
    shown: 'notes.wasm',
    reaches: [],
    declared: { package: '@acme/notes', capabilities: ['models'] },
    moduleHost: { models },
  });
  if (loaded.kind !== 'adapter') throw new Error(`notes loaded as ${loaded.kind}`);
  const failures: string[] = [];
  const notes: AdapterModuleDefinition = {
    ...loaded,
    create: (ctx, creation) => {
      const adapter = loaded.create(ctx, creation);
      const createRecord = adapter.createRecord.bind(adapter);
      adapter.createRecord = (input) =>
        createRecord(input).catch((error: unknown) => {
          failures.push(error instanceof Error ? error.message : String(error));
          throw error;
        });
      return adapter;
    },
  };
  return { notes, failures };
}

async function hostWith(limits: EmbeddedRunLimits) {
  const { asked, models } = sevenEach();
  const { notes, failures } = await notesKeepingFailures(models);
  const host = createEmbeddedHost({ modules: [{ module: notes, package: '@acme/notes' }], moduleHost: () => ({ log: SILENT }), limits });
  await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
  return { asked, failures, host };
}

async function write(host: Awaited<ReturnType<typeof hostWith>>['host'], title: string) {
  expect(await host.save('acme', { name: `write${title}`, source: writing(title) })).toEqual({ saved: true, listens: 1 });
  const [ran, ...more] = await host.run('acme', { program: `write${title}` });
  expect(more).toEqual([]);
  return ran?.outcome;
}

test("an adapter component's second ask past what the step's call carries is refused in listen-fire's words, and the run parks at its cap", async () => {
  const { asked, failures, host } = await hostWith({ costCapMicrodollars: 7 });
  const outcome = await write(host, 'One');
  expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: 7 }]);
  expect(failures).toEqual([expect.stringContaining(BUDGET_SPENT)]);
  expect(outcome).toEqual({ ok: true, parked: true, spentMicrodollars: 7, writes: [] });
});

test("an adapter component's second ask carries the step's figure less the first ask's cost", async () => {
  const { asked, failures, host } = await hostWith({ costCapMicrodollars: 100 });
  const outcome = await write(host, 'One');
  expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: 100 }, { remainingMicrodollars: 93 }]);
  expect(failures).toEqual([]);
  expect(outcome).toMatchObject({ ok: true, spentMicrodollars: 14 });
});

test('two runs side by side on one component instance each carry their own figure with their asks', async () => {
  // Two products' hosts with different caps, one loaded component: the asks of both writes are in flight together.
  const asked: HostModelRequestShape[] = [];
  let inFlight = 0;
  let most = 0;
  let bothAsked: () => void = () => {};
  const together = new Promise<void>((done) => (bothAsked = done));
  const models: HostModels = async (request) => {
    asked.push(request);
    inFlight += 1;
    most = Math.max(most, inFlight);
    if (asked.length === 2) bothAsked();
    // A give up timer for a run that never meets its neighbour, cleared once it has: a pending one holds its test worker open.
    let giveUp: NodeJS.Timeout | undefined;
    await Promise.race([together, new Promise((done) => (giveUp = setTimeout(done, 5_000)))]);
    clearTimeout(giveUp);
    inFlight -= 1;
    return { text: 'named', cost: [{ microdollars: 7, label: 'fake/model' }] };
  };
  const { notes } = await notesKeepingFailures(models);
  const hostOf = async (costCapMicrodollars: number) => {
    const host = createEmbeddedHost({ modules: [{ module: notes, package: '@acme/notes' }], moduleHost: () => ({ log: SILENT }), limits: { costCapMicrodollars } });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    return host;
  };
  const [wide, narrow] = await Promise.all([hostOf(1000), hostOf(50)]);
  const outcomes = await Promise.all([write(wide, 'One'), write(narrow, 'Two')]);
  expect(outcomes).toEqual([expect.objectContaining({ ok: true, spentMicrodollars: 14 }), expect.objectContaining({ ok: true, spentMicrodollars: 14 })]);
  expect(most).toBe(2);
  const carried = (title: string) => asked.filter((request) => request.userMessage === title).map((request) => request.budget?.remainingMicrodollars);
  expect(carried('One')).toEqual([1000, 993]);
  expect(carried('Two')).toEqual([50, 43]);
});
