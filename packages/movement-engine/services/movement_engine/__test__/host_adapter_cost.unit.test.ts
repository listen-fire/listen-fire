// What a module spends during a call made through the public stand-in (`hostAdapter`) reaches the run once.
// The host's adapter table answers it on the call's answer, as listen-fire's host does; the stand-in charges it to
// the run's ledger it is given, as the Rust engine's shim charges it (`rust_host.ts` `adapters.call`), and the
// segment's close charges nothing more. Each call carries the ledger's budget, which the host puts on the module's
// envelope.

import { HOST_FAMILIES_VERSION, tenantIdOf } from 'engine-contracts';
import { LANGUAGE_VERSION } from 'movement-lang';

import type { Adapter } from '../../translation_graph/adapter';
import { reportRunCost } from '../../../lib/run_spend';
import { stepCallBudget } from 'module-runtime/step_call';
import { RunLedger } from '../segment_context';
import { inProcessHost } from '../../embed/in_process_host';
import { hostAdapter, hostSegments, segmentScopedCalls } from '../../../public/host';

const ACME = tenantIdOf('00000000-0000-0000-0000-0000000000a3');

/** A CRM whose write asks a model first, as a module's kit charges the ask the door answered. */
function crm(carried: unknown[]): Adapter {
  return {
    adapterType: 'crm',
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [],
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    createRecord: async () => {
      carried.push(stepCallBudget());
      reportRunCost({ source: { kind: 'adapter', name: 'fake/model' }, microdollars: 7 });
      return { adapterType: 'crm', externalId: 'r1', recordType: 'Company', data: {} };
    },
    updateRecord: async () => {
      throw new Error('not used');
    },
    deleteRecord: async () => ({}),
  };
}

test("a module's spend during a call through the public stand-in is charged to the run's ledger once, and the call carries its budget", async () => {
  const carried: unknown[] = [];
  // The production host's segment bookkeeping and call scope, as a product's host is built (`movement-engine/public/host`).
  const host = inProcessHost({ adapters: { resolve: () => crm(carried), ...segmentScopedCalls }, credentials: { belongsTo: () => true }, segment: hostSegments });
  const { segmentId } = await host.segment.open({ teamId: ACME, languageVersion: LANGUAGE_VERSION, hostFamiliesVersion: HOST_FAMILIES_VERSION, runId: 'run-1' });
  const resolved = await host.adapters.resolve({ adapterType: 'crm', role: 'target', segmentId });
  const ledger = new RunLedger({ capMicrodollars: 1000 });
  await hostAdapter({ host, segmentId, resolved, ledger }).createRecord({ recordType: 'Company', fields: {}, mutationContext: { source: { type: 'api' }, occurredAt: '2026-12-23T00:00:00.000Z' } });
  expect(ledger.spend).toEqual({ segmentMicrodollars: 7, runMicrodollars: 7, bySource: { 'adapter:fake/model': 7 } });
  expect(carried).toEqual([{ remainingMicrodollars: 1000 }]);
  expect(await host.segment.close({ segmentId })).toEqual({ cost: [] });
});
