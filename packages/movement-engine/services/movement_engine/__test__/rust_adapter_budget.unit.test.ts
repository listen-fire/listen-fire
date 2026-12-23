// A Node host that answers an adapter call `{ error: { kind: 'budget', message } }`, through the real engine:
// under a run cost cap the run meets its cap there; with no cap the statement fails with the host's message.

import { mockCatalogSnapshot, type InstanceSchema } from 'movement-lang';

import { tenantIdOf } from 'engine-contracts';
import { containerAssociation, type Adapter } from '../../translation_graph/adapter';
import { RunCostCapExceeded } from '../../../lib/run_cost';
import type { TriggerEvent } from '../../translation_graph/triggers/types';

import type { EngineHost } from '../host';
import { credentialIdsFor, makeTestHost } from '../test_host';
import { MovementRunFailed, runFailureCause, runMovement } from '../../../public/movement-engine';

const TEAM_ID = tenantIdOf('00000000-0000-0000-0000-0000000000a1');

const emailSchema: InstanceSchema = {
  positions: { message: { properties: { subject: 'text' }, edges: {} } },
  collections: {},
  writableRoots: {},
};

const crmSchema: InstanceSchema = {
  positions: { deal: { properties: { Name: 'text' }, edges: {} } },
  collections: { deals: { target: 'deal' } },
  writableRoots: { deal: { fields: { Name: 'text' }, resultShape: { externalId: 'text', Name: 'text' } } },
  refusals: { deal: [{ kind: 'LegalHold', fields: { Rule: 'text' } }] },
};

const catalog = mockCatalogSnapshot({
  adapters: {
    email: { constructionArgs: [{ name: 'credentials', kind: 'credential', required: true }], schema: emailSchema },
    attio: { constructionArgs: [{ name: 'credentials', kind: 'credential', required: true }], schema: crmSchema },
  },
  credentials: { dealflow_inbox: { adapters: ['email'] }, acme_main: { adapters: ['attio'] } },
});

const PRELUDE = [
  'import { email, attio } from adapters',
  'import { dealflow_inbox, acme_main } from credentials',
  'inbox = connect email using dealflow_inbox',
  'crm   = connect attio using acme_main',
  '',
].join('\n');

const WRITES = 'function m(msg: <inbox-[:message]->>) {\n  write crm-[:deals]-> { Name: "Kestrel" }\n}';

/** A CRM that takes every write; the host answers a write `budget`, as a host does whose module's model ask was refused. */
function crm(): Adapter {
  return {
    adapterType: 'attio',
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [],
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => undefined,
    getRelated: async () => [],
    createRecord: async () => ({ adapterType: 'attio', externalId: 'd1', data: {} }),
    updateRecord: async (input) => ({ adapterType: 'attio', externalId: input.externalId, data: {}, association: containerAssociation(input) }),
    deleteRecord: async () => ({}),
  };
}

async function run(options: { costCapMicrodollars?: number }) {
  const attio = crm();
  const email = { ...attio, adapterType: 'email' };
  const event: TriggerEvent = { pipelineInputId: 'pi-budget', adapterType: 'email', triggerType: 'webhook', payload: { subject: 'Kestrel' } };
  const served = makeTestHost({ adapters: { resolve: ({ adapterType }) => (adapterType === 'attio' ? attio : email) } });
  const seen: unknown[] = [];
  const host: EngineHost = {
    ...served,
    adapters: {
      ...served.adapters,
      call: async (call) => {
        seen.push(call.budget);
        return call.method === 'createRecord' ? { error: { kind: 'budget', message: 'spent' } } : served.adapters.call(call);
      },
    },
  };
  const error: unknown = await runMovement({
    source: PRELUDE + WRITES,
    event,
    teamId: TEAM_ID,
    catalog,
    credentialIds: credentialIdsFor(catalog, (name) => `cred-${name}`),
    host,
    ...options,
  }).then(
    () => undefined,
    (thrown: unknown) => thrown,
  );
  return { error, seen };
}

describe('a Node host that refuses an adapter call as budget', () => {
  it('under a cap the run meets its cap, from the engine\'s own figures', async () => {
    const ran = await run({ costCapMicrodollars: 1000 });
    if (!(ran.error instanceof MovementRunFailed)) throw new Error('the run fails');
    expect(runFailureCause(ran.error)).toBeInstanceOf(RunCostCapExceeded);
    expect(ran.seen).toContainEqual({ remainingMicrodollars: 1000 });
  });

  it('with no cap the statement fails with the host\'s message', async () => {
    const ran = await run({});
    if (!(ran.error instanceof MovementRunFailed)) throw new Error('the run fails');
    expect(runFailureCause(ran.error)).toMatchObject({ message: 'spent' });
    expect(ran.seen).toContainEqual({ remainingMicrodollars: null });
  });
});
