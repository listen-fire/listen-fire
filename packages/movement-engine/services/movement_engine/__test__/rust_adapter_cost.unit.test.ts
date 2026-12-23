// What a Node host's adapter call spent rides the call's own answer to the engine, as listen-fire's host
// answers it: a module's model ask made during the step is charged to the run on that step's answer,
// whether the call then answered or failed, and not again when the segment closes.

import { mockCatalogSnapshot, type InstanceSchema } from 'movement-lang';

import { tenantIdOf } from 'engine-contracts';
import { containerAssociation, type Adapter } from '../../translation_graph/adapter';
import { reportRunCost } from '../../../lib/run_spend';
import type { TriggerEvent } from '../../translation_graph/triggers/types';

import { credentialIdsFor, makeTestHost } from '../test_host';
import { MovementRunFailed, runMovement } from '../../../public/movement-engine';

const TEAM_ID = tenantIdOf('00000000-0000-0000-0000-0000000000a2');

const emailSchema: InstanceSchema = {
  positions: { message: { properties: { subject: 'text' }, edges: {} } },
  collections: {},
  writableRoots: {},
};

const crmSchema: InstanceSchema = {
  positions: { deal: { properties: { Name: 'text' }, edges: {} } },
  collections: { deals: { target: 'deal' } },
  writableRoots: { deal: { fields: { Name: 'text' }, resultShape: { externalId: 'text', Name: 'text' } } },
};

const catalog = mockCatalogSnapshot({
  adapters: {
    email: { constructionArgs: [{ name: 'credentials', kind: 'credential', required: true }], schema: emailSchema },
    attio: { constructionArgs: [{ name: 'credentials', kind: 'credential', required: true }], schema: crmSchema },
  },
  credentials: { dealflow_inbox: { adapters: ['email'] }, acme_main: { adapters: ['attio'] } },
});

const SOURCE = [
  'import { email, attio } from adapters',
  'import { dealflow_inbox, acme_main } from credentials',
  'inbox = connect email using dealflow_inbox',
  'crm   = connect attio using acme_main',
  '',
  'function m(msg: <inbox-[:message]->>) {\n  write crm-[:deals]-> { Name: "Kestrel" }\n}',
].join('\n');

/** A CRM whose write asks a model first, as a module's kit charges the ask the door answered. */
function crm(options: { fails: boolean }): Adapter {
  return {
    adapterType: 'attio',
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [],
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => undefined,
    getRelated: async () => [],
    createRecord: async () => {
      reportRunCost({ source: { kind: 'adapter', name: 'fake/model' }, microdollars: 7 });
      if (options.fails) throw new Error('the vendor refused');
      return { adapterType: 'attio', externalId: 'd1', data: {} };
    },
    updateRecord: async (input) => ({ adapterType: 'attio', externalId: input.externalId, data: {}, association: containerAssociation(input) }),
    deleteRecord: async () => ({}),
  };
}

function hostFor(options: { fails: boolean }) {
  const attio = crm(options);
  const email = { ...attio, adapterType: 'email' };
  const host = makeTestHost({ adapters: { resolve: ({ adapterType }) => (adapterType === 'attio' ? attio : email) } });
  const answers: unknown[] = [];
  const closed: unknown[] = [];
  return {
    answers,
    closed,
    host: {
      ...host,
      adapters: {
        ...host.adapters,
        call: async (call: Parameters<typeof host.adapters.call>[0]) => {
          const answer = await host.adapters.call(call);
          if (call.method === 'createRecord') answers.push(answer);
          return answer;
        },
      },
      segment: {
        ...host.segment,
        close: async (input: Parameters<typeof host.segment.close>[0]) => {
          const answer = await host.segment.close(input);
          closed.push(answer);
          return answer;
        },
      },
    },
  };
}

const event: TriggerEvent = { pipelineInputId: 'pi-cost', adapterType: 'email', triggerType: 'webhook', payload: { subject: 'Kestrel' } };

const run = (host: ReturnType<typeof hostFor>['host']) =>
  runMovement({ source: SOURCE, event, teamId: TEAM_ID, catalog, credentialIds: credentialIdsFor(catalog, (name) => `cred-${name}`), host });

describe("a Node host's adapter call answers what it spent", () => {
  it('a call that answers carries its cost, and the run is charged it once', async () => {
    const ran = hostFor({ fails: false });
    const result = await run(ran.host);
    expect(ran.answers).toEqual([expect.objectContaining({ cost: [{ source: 'adapter:fake/model', microdollars: 7 }] })]);
    expect(result.spentMicrodollars).toBe(7);
    expect(result.spentBySource).toEqual({ 'adapter:fake/model': 7 });
  });

  it('a call that fails carries what it spent before it failed', async () => {
    const ran = hostFor({ fails: true });
    const error: unknown = await run(ran.host).then(
      () => undefined,
      (thrown: unknown) => thrown,
    );
    if (!(error instanceof MovementRunFailed)) throw new Error('the run fails');
    expect(ran.answers).toEqual([expect.objectContaining({ error: expect.objectContaining({ message: 'the vendor refused' }), cost: [{ source: 'adapter:fake/model', microdollars: 7 }] })]);
  });
});
