// A Node host whose adapter answers a write with `warnings`, through the real engine: a list of text
// is a warning on the run for each text, and a value that is not a list of text keeps the write and
// is one warning (the wire passes the member through unread).

import { mockCatalogSnapshot, type InstanceSchema } from 'movement-lang';

import { tenantIdOf } from 'engine-contracts';
import { containerAssociation, type Adapter } from '../../translation_graph/adapter';
import type { TriggerEvent } from '../../translation_graph/triggers/types';

import type { EngineHost } from '../host';
import { credentialIdsFor, makeTestHost } from '../test_host';
import { runMovement } from '../../../public/movement-engine';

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

/** A CRM that takes every write, answering it with `warnings`. */
function crm(warnings: unknown): Adapter {
  return {
    adapterType: 'attio',
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [],
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => undefined,
    getRelated: async () => [],
    createRecord: async () => ({ adapterType: 'attio', externalId: 'd1', data: {}, warnings } as never),
    updateRecord: async (input) => ({ adapterType: 'attio', externalId: input.externalId, data: {}, association: containerAssociation(input) }),
    deleteRecord: async () => ({}),
  };
}

async function run(warnings: unknown) {
  const attio = crm(warnings);
  const email = { ...attio, adapterType: 'email' };
  const event: TriggerEvent = { pipelineInputId: 'pi-warnings', adapterType: 'email', triggerType: 'webhook', payload: { subject: 'Kestrel' } };
  const trace: unknown[] = [];
  const host: EngineHost = makeTestHost({ adapters: { resolve: ({ adapterType }) => (adapterType === 'attio' ? attio : email) }, trace: trace as never[] });
  const result = await runMovement({
    source: PRELUDE + WRITES,
    event,
    teamId: TEAM_ID,
    catalog,
    credentialIds: credentialIdsFor(catalog, (name) => `cred-${name}`),
    host,
  });
  return { result, warnings: (result.trace as Array<{ kind: string; code?: string; message?: string }>).filter((entry) => entry.kind === 'warning') };
}

describe('a write whose adapter answers warnings, through the real engine', () => {
  it('answering warnings that are not a list of text completes, and the run holds the one warning', async () => {
    const ran = await run(5);
    expect(ran.warnings).toEqual([expect.objectContaining({ code: 'MOVENG_WRITE_WARNING', message: expect.stringContaining('the module answered warnings that are not a list of text') })]);
  });

  it('answering a list of text holds one warning for each text', async () => {
    const ran = await run(['a', 'b']);
    expect(ran.warnings.map((entry) => entry.message)).toEqual([expect.stringMatching(/: a$/), expect.stringMatching(/: b$/)]);
  });
});
