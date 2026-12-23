// What a Node host's adapter call spent rides the call's own answer to the engine, as listen-fire's host
// answers it: a module's model ask made during the step is charged to the run on that step's answer,
// whether the call then answered or failed, and not again when the segment closes. A module's model ask
// refused past the run's budget fails the call as listen-fire's host fails it: the engine is answered the
// budget's refusal in listen-fire's words, with what the call spent, and the run meets its cap.

import { mockCatalogSnapshot, type InstanceSchema } from 'movement-lang';

import { BUDGET_SPENT_MESSAGE, tenantIdOf, type WireBudgetShape } from 'engine-contracts';
import { stepCallBudget } from 'module-runtime/step_call';
import { RunCostCapExceeded } from '../../../lib/run_cost';
import { containerAssociation, type Adapter } from '../../translation_graph/adapter';
import { reportRunCost } from '../../../lib/run_spend';
import type { TriggerEvent } from '../../translation_graph/triggers/types';

import { credentialIdsFor, makeTestHost } from '../test_host';
import { MovementRunFailed, runFailureCause, runMovement } from '../../../public/movement-engine';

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
/** What the module kit throws in process when the door refused a model ask past the budget the call carried. */
class ModelBudgetSpentError extends Error {
  override readonly name = 'ModelBudgetSpentError';
}

type Failing = ({ fails: false } | { fails: true; with?: Error }) & { carried?: Array<WireBudgetShape | undefined> };

function crm(options: Failing): Adapter {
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
      options.carried?.push(stepCallBudget());
      reportRunCost({ source: { kind: 'adapter', name: 'fake/model' }, microdollars: 7 });
      if (options.fails) throw options.with ?? new Error('the vendor refused');
      return { adapterType: 'attio', externalId: 'd1', data: {} };
    },
    updateRecord: async (input) => ({ adapterType: 'attio', externalId: input.externalId, data: {}, association: containerAssociation(input) }),
    deleteRecord: async () => ({}),
  };
}

function hostFor(options: Failing) {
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

const run = (host: ReturnType<typeof hostFor>['host'], limits: { costCapMicrodollars?: number } = {}) =>
  runMovement({ source: SOURCE, event, teamId: TEAM_ID, catalog, credentialIds: credentialIdsFor(catalog, (name) => `cred-${name}`), host, ...limits });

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

  it("a module's ask refused past the budget answers the budget's refusal in listen-fire's words, and the run meets its cap", async () => {
    const ran = hostFor({ fails: true, with: new ModelBudgetSpentError('the door said spent') });
    const error: unknown = await run(ran.host, { costCapMicrodollars: 1000 }).then(
      () => undefined,
      (thrown: unknown) => thrown,
    );
    if (!(error instanceof MovementRunFailed)) throw new Error('the run fails');
    expect(runFailureCause(error)).toBeInstanceOf(RunCostCapExceeded);
    expect(ran.answers).toEqual([{ error: { kind: 'budget', message: BUDGET_SPENT_MESSAGE }, cost: [{ source: 'adapter:fake/model', microdollars: 7 }] }]);
  });

  it("a step's call carries what the run may still spend to the module, as listen-fire's host sends it on the module's envelope", async () => {
    const capped: Array<WireBudgetShape | undefined> = [];
    await run(hostFor({ fails: false, carried: capped }).host, { costCapMicrodollars: 1000 });
    expect(capped).toEqual([{ remainingMicrodollars: 1000 }]);
    const uncapped: Array<WireBudgetShape | undefined> = [];
    await run(hostFor({ fails: false, carried: uncapped }).host);
    expect(uncapped).toEqual([{ remainingMicrodollars: null }]);
  });
});
