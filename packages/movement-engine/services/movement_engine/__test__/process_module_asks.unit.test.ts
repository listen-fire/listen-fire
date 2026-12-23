// A module served as a process asks the host's models through a real run of the Node host: each step's call
// carries the run's figure on the module's envelope (the process client), the module's kit hands it on with each
// ask less what the call's earlier asks cost, and an ask at zero is refused in listen-fire's words, so the run
// meets its cap. The models door here answers as listen-fire's door does (`crates/lf/src/llm_calls.rs`
// `Meter::open`: zero or less is refused); the door's own refusal is tested with the door.

import { mockCatalogSnapshot, type InstanceSchema } from 'movement-lang';

import { BASE_RUNTIME_CAPABILITIES, BUDGET_SPENT_MESSAGE, tenantIdOf, type HostModelRequestShape, type WriteInput } from 'engine-contracts';
import { defineModule, modelsAsking, serveModule, type ModelsFor } from 'module-kit';

import { RunCostCapExceeded } from '../../../lib/run_cost';
import type { Adapter } from '../../translation_graph/adapter';
import { createRemoteAdapter, fetchRemoteManifest } from '../../translation_graph/adapters/remote';
import type { TriggerEvent } from '../../translation_graph/triggers/types';
import { credentialIdsFor, makeTestHost } from '../test_host';
import { MovementRunFailed, runFailureCause, runMovement } from '../../../public/movement-engine';

jest.setTimeout(60_000);

const TEAM_ID = tenantIdOf('00000000-0000-0000-0000-0000000000a3');
const quiet = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

const catalog = mockCatalogSnapshot({
  adapters: {
    email: { constructionArgs: [{ name: 'credentials', kind: 'credential', required: true }], schema: { positions: { message: { properties: { subject: 'text' }, edges: {} } }, collections: {}, writableRoots: {} } },
    notes: {
      constructionArgs: [{ name: 'credentials', kind: 'credential', required: true }],
      schema: {
        positions: { note: { properties: { Title: 'text' }, edges: {} } },
        collections: { notes: { target: 'note' } },
        writableRoots: { note: { fields: { Title: 'text' }, resultShape: { externalId: 'text', Title: 'text' } } },
      } satisfies InstanceSchema,
    },
  },
  credentials: { dealflow_inbox: { adapters: ['email'] }, acme_notes: { adapters: ['notes'] } },
});

const SOURCE = [
  'import { email, notes } from adapters',
  'import { dealflow_inbox, acme_notes } from credentials',
  'inbox = connect email using dealflow_inbox',
  'book  = connect notes using acme_notes',
  '',
  'function m(msg: <inbox-[:message]->>) {\n  write book-[:notes]-> { Title: "Kestrel" }\n}',
].join('\n');

const event: TriggerEvent = { pipelineInputId: 'pi-process-asks', adapterType: 'email', triggerType: 'webhook', payload: { subject: 'Kestrel' } };

/** A module whose write asks the models twice, one ask after the other, and lets a refusal fail the call. */
const notes = defineModule({
  kind: 'adapter',
  name: '@acme/notes',
  manifest: { adapterType: 'notes', displayName: 'Notes', supportedTriggers: [], methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'] },
  credentials: [],
  create: (ctx) => ({
    adapterType: 'notes',
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => [],
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    async createRecord(input: WriteInput) {
      const title = String(input.fields['Title']);
      const first = await ctx.models.chat({ label: 'notes.first', system: 'Name it', userMessage: title });
      const second = await ctx.models.chat({ label: 'notes.second', system: 'Name it', userMessage: title });
      return { adapterType: 'notes', externalId: title, data: { Title: `${first} / ${second}` } };
    },
    updateRecord: async () => {
      throw new Error('nothing to update');
    },
    deleteRecord: async () => {
      throw new Error('nothing to delete');
    },
  }),
});

/** The host's models door: every ask kept, answered at 7 microdollars, refused at zero or less in listen-fire's words. */
function sevenEach(): { asked: HostModelRequestShape[]; models: ModelsFor } {
  const asked: HostModelRequestShape[] = [];
  const door = async (request: HostModelRequestShape) => {
    asked.push(request);
    const left = request.budget?.remainingMicrodollars;
    if (typeof left === 'number' && left <= 0) return { error: { kind: 'budget', message: BUDGET_SPENT_MESSAGE }, cost: [] };
    return { text: 'named', cost: [{ microdollars: 7, label: 'fake/model' }] };
  };
  return { asked, models: (spend, call) => modelsAsking(door)(spend, call.budget) };
}

async function runServed(limits: { costCapMicrodollars?: number }) {
  const { asked, models } = sevenEach();
  const served = await serveModule({ definition: notes, log: quiet, models });
  try {
    const config = { adapterType: 'notes', teamId: TEAM_ID, baseUrl: `http://127.0.0.1:${served.port}/`, authStrategy: { kind: 'bearer' as const }, credentialsId: 'cred-notes' };
    const remote = createRemoteAdapter({ config, secret: '', cacheScopeId: 'scope-1', manifest: await fetchRemoteManifest(config, ''), documents: { put: async () => ({}) } as never });
    const failures: string[] = [];
    const createRecord = remote.createRecord.bind(remote);
    remote.createRecord = (input) =>
      createRecord(input).catch((error: unknown) => {
        failures.push(error instanceof Error ? error.message : String(error));
        throw error;
      });
    const email: Adapter = {
      adapterType: 'email',
      supportedTriggers: [],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [],
      describe: async () => null,
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => undefined,
      getRelated: async () => [],
      createRecord: async () => {
        throw new Error('the inbox is read only');
      },
      updateRecord: async () => {
        throw new Error('the inbox is read only');
      },
      deleteRecord: async () => ({}),
    };
    const host = makeTestHost({ adapters: { resolve: ({ adapterType }) => (adapterType === 'notes' ? remote : email) } });
    const ran = await runMovement({ source: SOURCE, event, teamId: TEAM_ID, catalog, credentialIds: credentialIdsFor(catalog, (name) => `cred-${name}`), host, ...limits }).then(
      (result) => ({ result }),
      (thrown: unknown) => ({ thrown }),
    );
    return { asked, failures, ran };
  } finally {
    await new Promise((done) => served.server.close(() => done(undefined)));
  }
}

describe("a module served as a process asks the host's models twice in one step", () => {
  it("its second ask past what the step's call carries is refused in listen-fire's words, and the run meets its cap", async () => {
    const { asked, failures, ran } = await runServed({ costCapMicrodollars: 7 });
    expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: 7 }, { remainingMicrodollars: 0 }]);
    expect(failures).toEqual([expect.stringContaining(BUDGET_SPENT_MESSAGE)]);
    if (!('thrown' in ran) || !(ran.thrown instanceof MovementRunFailed)) throw new Error('the run fails');
    expect(runFailureCause(ran.thrown)).toBeInstanceOf(RunCostCapExceeded);
  });

  it("its second ask carries the step's figure less the first ask's cost, and the run is charged both", async () => {
    const { asked, failures, ran } = await runServed({ costCapMicrodollars: 100 });
    expect(asked.map((request) => request.budget)).toEqual([{ remainingMicrodollars: 100 }, { remainingMicrodollars: 93 }]);
    expect(failures).toEqual([]);
    expect('result' in ran && ran.result.spentMicrodollars).toBe(14);
  });
});
