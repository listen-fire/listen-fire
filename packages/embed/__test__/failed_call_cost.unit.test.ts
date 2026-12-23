// A priced call that fails after its vendor billed it is charged by the one route every other cost takes, as
// listen-fire charges it (docs/contracts/host-families.md, `llm.extractCall.call`): the host answers the engine
// `{ error, cost }`, the engine charges the cost to its ledger and fails the call with the host's error. So the
// run's total holds the bill, the engine's account agrees with the host's (no "the Rust engine reports spending"
// failure), and the cap meets the cost at the segment's next priced call. A failure that spent nothing charges nothing.

import { readFileSync } from 'node:fs';
import path from 'node:path';

import type { Adapter } from 'movement-engine/public/adapter';
import { pricedModels } from 'movement-engine/public/embed';
import { SlotRefused } from 'movement-engine/public/module-wire';
import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';
import { defineModule, type AdapterModuleMethods, type ModuleContext, type ModuleLog } from 'module-kit';
import { loadModuleBytes } from 'module-kit/component_host';
import type { RoleComponent } from 'module-kit/component_role_host';

import { createEmbeddedHost, memoryEmbeddedHostStore, type EmbeddedHostOptions, type EmbeddedRunLimits } from '..';
import { hostModelsOverRole, modelsOverRole } from '../roles';

jest.setTimeout(180_000);

const ASKER_WASM = path.resolve(__dirname, '../../../apps/cli/src/__test__/model_asker/asker.wasm');
const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const SPENT = { inputTokens: 10, outputTokens: 5 };
const TRUNCATION = "Extraction 'movement_extract_call' produced no complete answer: the model hit the 32000-token output ceiling and was still truncated after 1 continuation (EXTRACTION_OUTPUT_BUDGET off).";

type Asked = { method: string; params: Record<string, unknown> };

/** A models role module that answers each `models.call` by `answer`, and keeps what it was asked. */
function modelsRole(answer: (params: Record<string, unknown>) => unknown): RoleComponent & { asked: Asked[] } {
  const asked: Asked[] = [];
  return {
    role: 'models',
    package: 'models=@acme/models',
    manifest: { protocolVersion: 2, protocolMinor: 0, name: 'acme_models', kind: 'core', slot: 'models', methods: [] },
    asked,
    handle: async () => {
      throw new Error('the fake answers calls, not envelopes');
    },
    call: async (method, params) => {
      asked.push({ method, params });
      return answer(params);
    },
  };
}

/** Every reply cut off after one continuation, billed 7 microdollars. */
const cutShort = () => ({ text: '{"Line":', usage: SPENT, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }], truncated: true, continuations: 1 });

const NODES = `node Welcome: "a welcome for a company" {
  Line: <text> "one friendly line welcoming the company, by name"
}

node Shorter: "a shorter line" {
  Line: <text> "the same line, shortened"
}
`;

const ONE_CALL = `${NODES}
function welcome(run: <manual-[:Invocations]->>) {
  line = extractOne(["Acme"], Welcome)?.Line ?? "unnamed"
  if (line == "") { fail("no line") }
}

listen to manual-[:Invocations]-> fire welcome
`;

// Two calls one after the other, the first one's failure forgiven: the second is the segment's next priced call.
const TWO_CALLS = `${NODES}
function welcome(run: <manual-[:Invocations]->>) {
  both = all(() => {
    return extractOne(["Acme"], Welcome)?.Line
  }, () => {
    return extractOne(["Acme"], Shorter)?.Line
  }, { concurrency: 1, onError: "ignore" })
}

listen to manual-[:Invocations]-> fire welcome
`;

/** One run of `source` in a Node product's host; the run's outcome and its total as the host's store keeps it. */
async function runOnce(input: { source: string; options?: Partial<EmbeddedHostOptions>; limits?: EmbeddedRunLimits }) {
  const store = memoryEmbeddedHostStore();
  const host = createEmbeddedHost({ modules: [], moduleHost: () => ({ log: SILENT }), ...input.options, store, ...(input.limits !== undefined ? { limits: input.limits } : {}) });
  expect(await host.save('acme', { name: 'welcome', source: input.source })).toEqual({ saved: true, listens: 1 });
  const [ran, ...more] = await host.run('acme', { program: 'welcome' });
  expect(more).toEqual([]);
  if (ran === undefined) throw new Error('nothing ran');
  return { outcome: ran.outcome, total: (await store.runs.get(ran.runId))?.spentMicrodollars };
}

const extractingBy = (role: RoleComponent): Partial<EmbeddedHostOptions> => ({ engine: { llm: pricedModels({ extractCall: modelsOverRole(role).extractCall }) } });

describe('an extraction cut short after its vendor billed it', () => {
  test("fails the run with the extraction's own error, and the run's total is the bill, charged once", async () => {
    const role = modelsRole(cutShort);
    const { outcome, total } = await runOnce({ source: ONE_CALL, options: extractingBy(role) });
    // The engine's account and the host's agree, or the run would fail with "the Rust engine reports spending ...".
    expect(outcome).toEqual({ ok: false, error: TRUNCATION });
    expect(total).toBe(7);
    expect(role.asked.map(({ method }) => method)).toEqual(['models.call']);
  });

  test('meets the cap at the next priced call of the same segment: that call is never made and the run parks', async () => {
    const role = modelsRole(cutShort);
    const { outcome, total } = await runOnce({ source: TWO_CALLS, options: extractingBy(role), limits: { costCapMicrodollars: 5 } });
    expect(outcome).toEqual({ ok: true, parked: true, spentMicrodollars: 7, writes: [] });
    expect(total).toBe(7);
    expect(role.asked.map(({ method }) => method)).toEqual(['models.call']);
  });
});

test('a model call that fails having spent nothing charges nothing, and the run fails with the role\'s error', async () => {
  const role = modelsRole(() => {
    throw new SlotRefused('models.call', 'vendor_failed', 'the vendor is down');
  });
  const { outcome, total } = await runOnce({ source: ONE_CALL, options: extractingBy(role) });
  expect(outcome).toEqual({ ok: false, error: 'models=@acme/models: models.call: the vendor is down' });
  expect(total).toBe(0);
});

describe("a plugin module's call that fails after its model ask was billed", () => {
  const ASKS_THEN_FAILS = `import { \`@acme/asker\` as asker } from plugins

function welcome(run: <manual-[:Invocations]->>) {
  named = asker.askThenFail("Vireo")
  if (named == "") { fail("no name") }
}

listen to manual-[:Invocations]-> fire welcome
`;

  const ASKS_THEN_FAILS_THEN_EXTRACTS = `import { \`@acme/asker\` as asker } from plugins

${NODES}
function welcome(run: <manual-[:Invocations]->>) {
  both = all(() => {
    return asker.askThenFail("Vireo")
  }, () => {
    return extractOne(["Acme"], Welcome)?.Line
  }, { concurrency: 1, onError: "ignore" })
}

listen to manual-[:Invocations]-> fire welcome
`;

  async function askerOver(role: RoleComponent): Promise<Partial<EmbeddedHostOptions>> {
    const asker = await loadModuleBytes(new Uint8Array(readFileSync(ASKER_WASM)), {
      name: 'asker',
      shown: 'asker.wasm',
      reaches: [],
      declared: { package: '@acme/asker', capabilities: ['models'] },
      moduleHost: { models: hostModelsOverRole(role) },
    });
    if (asker.kind !== 'plugin') throw new Error(`asker loaded as ${asker.kind}`);
    return { modules: [{ plugin: asker, package: '@acme/asker' }], ...extractingBy(role) };
  }

  const answersSeven = () => ({ text: 'Vireo, named', usage: SPENT, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] });

  test("fails the run with the plugin's error, and the run's total is the ask's bill", async () => {
    const role = modelsRole(answersSeven);
    const { outcome, total } = await runOnce({ source: ASKS_THEN_FAILS, options: await askerOver(role) });
    expect(outcome).toEqual({ ok: false, error: expect.stringContaining('asked, answered "Vireo, named", and failed after') });
    expect(total).toBe(7);
  });

  test("meets the cap at the segment's next priced call", async () => {
    const role = modelsRole(answersSeven);
    const { outcome, total } = await runOnce({ source: ASKS_THEN_FAILS_THEN_EXTRACTS, options: await askerOver(role), limits: { costCapMicrodollars: 5 } });
    expect(outcome).toEqual({ ok: true, parked: true, spentMicrodollars: 7, writes: [] });
    expect(total).toBe(7);
    expect(role.asked.map(({ params }) => params.label)).toEqual(['asker.ask-then-fail']);
  });
});

test("an adapter module's call that fails after it was billed fails the run, and the run's total is the bill", async () => {
  const create = (ctx: ModuleContext): AdapterModuleMethods => {
    const adapter: Adapter = {
      adapterType: 'notes',
      supportedTriggers: ['webhook'],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [{ typeId: 'Note', displayName: 'Note', readable: true, writable: true, listenable: true, delivery: 'connection' }],
      describe: async (typeId) =>
        typeId === 'Note'
          ? { typeId, displayName: 'Note', fields: [{ fieldId: 'Title', displayName: 'Title', kind: 'string' as const, writable: true, required: false }], references: [] }
          : null,
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => null,
      getRelated: async () => [],
      createRecord: async () => {
        ctx.spend.charge({ microdollars: 7, label: 'fake/model' });
        throw new Error('the notes service failed after its model was billed');
      },
      updateRecord: async () => {
        throw new Error('not used');
      },
      deleteRecord: async () => {
        throw new Error('not used');
      },
    };
    return adapter;
  };
  const notes = defineModule({
    kind: 'adapter',
    name: '@spending/notes',
    manifest: {
      adapterType: 'notes',
      displayName: 'Notes',
      description: 'A notes service whose writes ask a model.',
      supportedTriggers: ['webhook'],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'],
      declaredCredentials: ['notes'],
      introspectedSchema: true,
    },
    credentials: [{ name: 'notes', kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
  const store = memoryEmbeddedHostStore();
  const host = createEmbeddedHost({ modules: [notes], store, moduleHost: () => ({ log: SILENT }) });
  await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
  const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function welcome(run: <manual-[:Invocations]->>) {
  write book-[:Note]-> { Title: "one" }
}

listen to manual-[:Invocations]-> fire welcome
`;
  expect(await host.save('acme', { name: 'welcome', source })).toEqual({ saved: true, listens: 1 });
  const [ran] = await host.run('acme', { program: 'welcome' });
  expect(ran?.outcome).toEqual({ ok: false, error: expect.stringContaining('the notes service failed after its model was billed') });
  expect(ran === undefined ? undefined : (await store.runs.get(ran.runId))?.spentMicrodollars).toBe(7);
});
