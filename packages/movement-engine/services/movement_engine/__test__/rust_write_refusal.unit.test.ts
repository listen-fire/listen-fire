// A write a module refused, through the TypeScript host: an in-process module
// throws the kit's WriteRefusedError, the host copies its code and refusal to
// the engine, and the engine runs the program's handler (or fails the run by
// name for a kind the record type never declared).

import { mockCatalogSnapshot, type InstanceSchema } from 'movement-lang';
import { WriteRefusedError } from 'module-kit';

import { tenantIdOf } from 'engine-contracts';
import { containerAssociation, type Adapter } from '../../translation_graph/adapter';
import type { TriggerEvent } from '../../translation_graph/triggers/types';

import { credentialIdsFor, makeTestHost } from '../test_host';
import { MovementRunFailed, runFailureCause, runMovement } from '../../../public/movement-engine';
import { MovementEngineError } from '../errors';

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

const HANDLED = [
  'function m(msg: <inbox-[:message]->>) {',
  '  write crm-[:deals]-> { Name: "Kestrel" } else (why) {',
  '    write crm-[:deals]-> { Name: "ask legal: ${why.Message}" }',
  '  }',
  '}',
].join('\n');

/** A CRM whose first create is refused as `kind`; the rest land. */
function refusingCrm(kind: string) {
  const created: unknown[] = [];
  const adapter: Adapter = {
    adapterType: 'attio',
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [],
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => undefined,
    getRelated: async () => [],
    async createRecord(input) {
      created.push(input.fields);
      if (created.length === 1) throw new WriteRefusedError({ kind, message: 'held for case C-7', fields: { Rule: 'R-12' } });
      return { adapterType: 'attio', externalId: `d${created.length}`, data: {} };
    },
    updateRecord: async (input) => ({ adapterType: 'attio', externalId: input.externalId, data: {}, association: containerAssociation(input) }),
    deleteRecord: async () => ({}),
  };
  return { adapter, created };
}

async function run(source: string, kind: string) {
  const crm = refusingCrm(kind);
  const email = { ...crm.adapter, adapterType: 'email' };
  const trace: never[] = [];
  const event: TriggerEvent = { pipelineInputId: 'pi-refusal', adapterType: 'email', triggerType: 'webhook', payload: { subject: 'Kestrel' } };
  try {
    const result = await runMovement({
      source: PRELUDE + source,
      event,
      teamId: TEAM_ID,
      catalog,
      credentialIds: credentialIdsFor(catalog, (name) => `cred-${name}`),
      host: makeTestHost({ adapters: { resolve: ({ adapterType }) => (adapterType === 'attio' ? crm.adapter : email) }, trace }),
    });
    return { result, created: crm.created, trace };
  } catch (error) {
    return { error, created: crm.created, trace };
  }
}

describe('a write the module refused, through the TypeScript host', () => {
  it('a handled refusal runs the handler, and the trace names the kind', async () => {
    const ran = await run(HANDLED, 'LegalHold');
    expect(ran.error).toBeUndefined();
    expect(ran.created).toEqual([{ Name: 'Kestrel' }, { Name: 'ask legal: held for case C-7' }]);
    const writes = (ran.result?.trace ?? []).filter((entry) => entry.kind === 'write');
    expect(writes).toContainEqual(expect.objectContaining({ outcome: 'failed', refused: 'LegalHold' }));
    expect(ran.result?.writes).toHaveLength(1);
  });

  it('a kind the record type never declared fails the run by name, caused by the refused call', async () => {
    const ran = await run(HANDLED, 'Frozen');
    expect(ran.created).toEqual([{ Name: 'Kestrel' }]);
    if (!(ran.error instanceof MovementRunFailed)) throw new Error('the run fails');
    const failure = runFailureCause(ran.error);
    expect(failure).toBeInstanceOf(MovementEngineError);
    expect(failure).toMatchObject({ code: 'MOVENG_WRITE_REFUSAL_UNDECLARED', message: expect.stringContaining('`Frozen`') });
    expect(Reflect.get(failure as object, 'cause')).toMatchObject({ detail: { code: 'write_not_applied', refusal: { kind: 'Frozen', message: 'held for case C-7' } } });
  });

  it('a write with no handler fails as it always did', async () => {
    const ran = await run('function m(msg: <inbox-[:message]->>) {\n  write crm-[:deals]-> { Name: "Kestrel" }\n}', 'LegalHold');
    if (!(ran.error instanceof MovementRunFailed)) throw new Error('the run fails');
    expect(runFailureCause(ran.error)).toMatchObject({ detail: { code: 'write_not_applied' } });
  });
});
