// A module loaded in process asks the product's models inside a step of a capped run (the product's `moduleHost`
// lends `models`), as a served module does (`models_budget_adapter_node.unit.test.ts`): the step's figure rides each
// ask, less what the call's earlier asks cost, and an ask at zero or less is refused in listen-fire's words. A models
// role is lent the same way, through the one `ModelsFor` the step call's figure rides: `modelsAsking` over the role's
// `hostModels`, which makes the role's price checks.

import type { HostModelRequestShape } from 'engine-contracts';
import type { Adapter } from 'movement-engine/public/adapter';
import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';
import { defineModule, modelsAsking, type AdapterModuleDefinition, type ModuleContext } from 'module-kit';
import type { HostModels } from 'module-kit/component_host';
import type { RoleComponent } from 'module-kit/component_role_host';

import { createEmbeddedHost, packagedRole, type EmbeddedRunLimits } from '..';

const BUDGET_SPENT = "this run's cost budget is spent: the priced call was refused before it started";

/** A notes module whose every write asks the models twice, and keeps what the second ask threw. */
function askingNotes(failures: string[]): AdapterModuleDefinition {
  const create = (ctx: ModuleContext) => {
    const adapter: Adapter = {
      adapterType: 'notes',
      supportedTriggers: [],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [{ typeId: 'Note', displayName: 'Note', readable: false, writable: true }],
      describe: async (typeId) =>
        typeId === 'Note'
          ? { typeId, displayName: 'Note', fields: [{ fieldId: 'Title', displayName: 'Title', kind: 'string' as const, writable: true, required: false }], references: [] }
          : null,
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => null,
      getRelated: async () => [],
      createRecord: async ({ recordType, fields }) => {
        try {
          for (const turn of ['one', 'two']) await ctx.models.chat({ label: 'in-process.test', system: 'name it', userMessage: turn });
        } catch (error) {
          failures.push(error instanceof Error ? error.message : String(error));
          throw error;
        }
        return { adapterType: 'notes', externalId: 'note-1', recordType, data: { ...fields } };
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
  return defineModule({
    kind: 'adapter',
    name: '@test/notes',
    manifest: {
      adapterType: 'notes',
      displayName: 'Notes',
      description: 'A notes service.',
      supportedTriggers: [],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'],
      declaredCredentials: ['notes'],
      introspectedSchema: true,
    },
    credentials: [{ name: 'notes', kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
}

const PROGRAM = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function saveNote(run: <manual-[:Invocations]->>) {
  write book-[:Note]-> { Title: "One" }
}

listen to manual-[:Invocations]-> fire saveNote
`;

/** How the module loaded in process is lent its models: the product's own, or a models role's. */
type Lent = { product: HostModels } | { role: RoleComponent };

async function runWith(limits: EmbeddedRunLimits, lent: Lent = { product: sevenEach }) {
  const asked: HostModelRequestShape[] = [];
  const failures: string[] = [];
  const notes = askingNotes(failures);
  const models = 'product' in lent ? lent.product : rolesModels(lent.role);
  const host = createEmbeddedHost({
    modules: [notes],
    limits,
    moduleHost: () => ({
      models: (spend, call) =>
        modelsAsking((request) => {
          asked.push(request);
          return models(request, { module: '@test/notes' });
        })(spend, call.budget),
    }),
  });
  await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
  expect(await host.save('acme', { name: 'saveNote', source: PROGRAM })).toEqual({ saved: true, listens: 1 });
  const [ran, ...more] = await host.run('acme', { program: 'saveNote' });
  expect(more).toEqual([]);
  return { asked, failures, outcome: ran?.outcome };
}

/** The product's models: each ask costs 7 microdollars. */
const sevenEach: HostModels = async () => ({ text: 'named', cost: [{ microdollars: 7, label: 'fake/model' }] });

function rolesModels(role: RoleComponent): HostModels {
  const packaged = packagedRole(role);
  if (packaged.role !== 'models') throw new Error('not a models role');
  return packaged.hostModels;
}

/** A models role module that answers every `models.call`, spending 7 microdollars, and publishes `prices` when given. */
function sevenEachRole(prices?: Record<string, unknown>): RoleComponent & { called: string[] } {
  const called: string[] = [];
  return {
    role: 'models',
    package: 'models=@acme/models',
    manifest: { protocolVersion: 2, protocolMinor: 0, name: 'acme_models', kind: 'core', slot: 'models', methods: prices !== undefined ? ['models.prices'] : [] },
    called,
    handle: async () => {
      throw new Error('the fake answers calls, not envelopes');
    },
    call: async (method) => {
      called.push(method);
      if (method === 'models.prices') return { prices };
      return { text: 'named', usage: { inputTokens: 3, outputTokens: 2 }, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] };
    },
  };
}

test('a module loaded in process, lent the models role, has its second ask in one step refused in the tool\'s words, and the run parks at its cap', async () => {
  const role = sevenEachRole();
  const { asked, failures, outcome } = await runWith({ costCapMicrodollars: 7 }, { role });
  expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: 7 }]);
  expect(role.called).toEqual(['models.call']);
  expect(failures).toEqual([expect.stringContaining(BUDGET_SPENT)]);
  expect(outcome).toEqual({ ok: true, parked: true, spentMicrodollars: 7, writes: [] });
});

test("a module loaded in process, lent the models role, is held to the role's price floor before the role is asked", async () => {
  // The prompt's two tokens at 1,000 microdollars a token cost more than the 7 the step has left.
  const role = sevenEachRole({ 'claude-sonnet-5': { input: 1_000, output: 0 } });
  const { failures, outcome } = await runWith({ costCapMicrodollars: 7 }, { role });
  expect(role.called).toEqual(['models.prices']);
  expect(failures).toEqual([expect.stringContaining(BUDGET_SPENT)]);
  expect(outcome).toMatchObject({ ok: true, parked: true, spentMicrodollars: 0 });
});

test('a module loaded in process has its second ask past the step figure refused, and the run parks at its cap', async () => {
  const { asked, failures, outcome } = await runWith({ costCapMicrodollars: 7 });
  expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: 7 }]);
  expect(failures).toEqual([expect.stringContaining(BUDGET_SPENT)]);
  expect(outcome).toEqual({ ok: true, parked: true, spentMicrodollars: 7, writes: [] });
});

test("a module loaded in process has its second ask carry the step's figure less the first ask's cost", async () => {
  const { asked, failures, outcome } = await runWith({ costCapMicrodollars: 100 });
  expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: 100 }, { remainingMicrodollars: 93 }]);
  expect(failures).toEqual([]);
  expect(outcome).toMatchObject({ ok: true, spentMicrodollars: 14 });
});

test('with no cap both asks are answered, each carrying no limit', async () => {
  const { asked, outcome } = await runWith({});
  expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: null }, { remainingMicrodollars: null }]);
  expect(outcome).toMatchObject({ ok: true, spentMicrodollars: 14 });
});
