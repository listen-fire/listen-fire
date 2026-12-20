// Affinity's limits are the host's: the module declares four requests in
// flight per credential and `hostLimits`, and every request it sends goes
// through the call's fetch, which asks the host before each one (a retry
// included) and reports a 429 to it.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { lentContext, refusingKv, type ModuleCredential } from 'module-kit';

import { affinityModule } from '../index';

const credential: ModuleCredential = { name: 'affinity', fields: async () => ({ apiKey: 'limits-key', baseUrl: 'https://affinity.test' }), update: async () => {} };
const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

describe("Affinity's limits", () => {
  const original = global.fetch;
  afterEach(() => {
    global.fetch = original;
  });

  it('declares four requests in flight per credential, kept by the host', () => {
    expect(affinityModule.limits).toEqual([{ scope: 'credential', concurrent: 4 }]);
    expect(affinityModule.hostLimits).toBe(true);
  });

  it("sends every request through the call's fetch, never the global one", async () => {
    global.fetch = async () => {
      throw new Error('the global fetch was used');
    };
    const sent: string[] = [];
    const adapter = affinityModule.create(lentContext({
      tenant: 'team-limits',
      credential,
      log: silent,
      files: {
        put: async () => {
          throw new Error('no files');
        },
        read: () => {
          throw new Error('no files');
        },
      },
      kv: refusingKv('no kv'),
      validateResults: false,
      fetch: async (input) => {
        sent.push(String(input));
        const path = new URL(String(input)).pathname;
        const answer = path === '/organizations/3' ? { id: 3, name: 'Acme', domain: 'acme.test', person_ids: [] } : [];
        return new Response(JSON.stringify(answer), { status: 200, headers: { 'content-type': 'application/json' } });
      },
    }));
    await adapter.readRecord?.({ recordType: 'Organization', externalId: '3', fieldIds: ['Name'] });
    expect(sent.length).toBeGreaterThan(0);
    expect(sent.every((url) => url.startsWith('https://affinity.test/'))).toBe(true);
  });
});
