// The branching chapter's type tests with a WHERE, RUN on the Rust engine
// against fakes of the systems they connect: on a created change the arm runs
// and writes, on an updated one it does not. engine_claims only checks these
// probes; from 0.13.0 to 0.18.1 each checked clean and its arm never ran.
//
// The run goes through the built language file. One built before 0.18.2's
// type test answers no to every such test; the built checker beside it says
// which it is (it knows MOV_IS_WHERE_MATCHES from 0.18.2). An old file fails
// this test with that reason, never skips it: a skip would pass the gate
// unrun.

import { LANGUAGE_VERSION } from 'movement-lang';
import { tenantIdOf } from 'engine-contracts';
import { makeStablePosition, positionData } from 'engine-contracts/catalog';
import type { Adapter } from 'movement-engine/public/adapter';
import { programCheck, runMovement } from 'movement-engine/public/movement-engine';
import { credentialIdsFor, makeTestHost } from 'movement-engine/public/testing';

import { CORE_CHAPTERS } from '../index';
import { HANDBOOK_CATALOG, claimsOf } from '../testing';

const TESTED = 'is <crm-[x:CompanyChange WHERE x.Kind == "created"]->>';

const probes = claimsOf(Object.values(CORE_CHAPTERS)).filter((claim) => claim.chapter === 'branching' && claim.status === 'runs' && claim.probe.includes(TESTED));

/** The function a probe defines, which a listen fires. */
function functionOf(probe: string): string {
  const name = /function `([^`]+)`/.exec(probe)?.[1];
  if (name === undefined) throw new Error(`no function in: ${probe}`);
  return name;
}

const builtKnowsTheTest = probes.length > 0
  && programCheck
    .checkPinnedInRust({ source: probes[0].probe, catalog: HANDBOOK_CATALOG, languageVersion: LANGUAGE_VERSION })
    .some((d) => d.code === 'MOV_IS_WHERE_MATCHES');

function fake(adapterType: string, written: string[]): Adapter {
  return {
    adapterType,
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [],
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async (input) => {
      const data = positionData(input.position);
      return typeof data === 'object' && data !== null ? Reflect.get(data, input.fieldId) : undefined;
    },
    getRelated: async (read) => {
      if (read.fieldId === 'Company') {
        return [{ position: makeStablePosition({ adapterType, recordType: 'Companies', recordId: 'co-1', data: { Name: 'Acme', Description: 'd', Domains: ['acme.test'] } }) }];
      }
      if (read.fieldId === 'Channels') {
        return [{ position: makeStablePosition({ adapterType, recordType: 'Channels', recordId: 'ch-1', data: { Name: 'automation-alerts' } }) }];
      }
      return [];
    },
    createRecord: async (input) => {
      written.push(`${adapterType} create ${input.recordType}`);
      return { adapterType, externalId: 'r1', data: {} };
    },
    updateRecord: async (input) => {
      written.push(`${adapterType} update ${input.recordType}`);
      return { adapterType, externalId: input.externalId, data: {}, association: 'none' };
    },
    deleteRecord: async () => ({}),
  };
}

/** The one write a created change makes the probe's arm do: the Slack post for the probe that notifies, else the company's update. */
function writtenBy(probe: string): RegExp {
  return probe.includes('Notify Company Change') ? /^slack create Message/ : /^attio update /;
}

/** What `probe`'s function writes when a change of `kind` arrives. */
async function writtenOn(probe: string, kind: string): Promise<string[]> {
  const written: string[] = [];
  await runMovement({
    source: probe,
    languageVersion: LANGUAGE_VERSION,
    movementName: functionOf(probe),
    event: {
      pipelineInputId: 'pi-branching',
      adapterType: 'attio',
      triggerType: 'arrival',
      arrival: { adapterType: 'attio', edge: 'Changes', landing: { recordId: 'chg-1', recordType: 'CompanyChange', fields: { Id: 'chg-1', Kind: kind, Record: 'co-1' } } },
    },
    teamId: tenantIdOf('00000000-0000-0000-0000-0000000000b7'),
    catalog: HANDBOOK_CATALOG,
    credentialIds: credentialIdsFor(HANDBOOK_CATALOG, (name) => `cred-${name}`),
    host: makeTestHost({ adapters: { resolve: ({ adapterType }) => fake(adapterType, written) } }),
    runId: `run-${kind}`,
    firedAt: '2026-12-24T09:00:00.000Z',
  });
  return written;
}

describe('the branching chapter\'s type tests with a WHERE run as the chapter says', () => {
  it('the chapter shows the form in runnable probes', () => {
    expect(probes.length).toBeGreaterThanOrEqual(2);
  });

  it('on a created change the arm writes, on an updated one it writes nothing', async () => {
    if (!builtKnowsTheTest) {
      throw new Error('the built language file predates 0.18.2\'s type test with a WHERE (its checker does not know MOV_IS_WHERE_MATCHES): rebuild the language file');
    }
    for (const claim of probes) {
      expect(await writtenOn(claim.probe, 'created')).toEqual([expect.stringMatching(writtenBy(claim.probe))]);
      expect(await writtenOn(claim.probe, 'updated')).toEqual([]);
    }
  });
});
