// Two of the attack's minor findings: a domain written with a trailing dot
// is the same domain (M2), and the names and emails a write searches for are
// not written to the log (M7).

const logged: unknown[][] = [];
jest.mock('movement-engine/public/log', () => {
  const record = (...args: unknown[]) => {
    logged.push(args);
  };
  return { logger: { debug: record, info: record, warn: record, error: record } };
});

import type { ResolveEntityInput } from 'movement-engine/public/adapter';

import { affinityAdapterPerCall, type AffinityAdapter } from '../adapter';
import { AffinityAPIClient } from '../api_client';
import { FakeAffinity } from './deal_sync_fixture';
import { globalFetch } from './global_fetch';

let tenants = 0;
function adapterOn(fake: FakeAffinity): AffinityAdapter {
  fake.install();
  tenants += 1;
  const apiKey = `minor-${tenants}`;
  const shape = new Map();
  return affinityAdapterPerCall({
    tenant: `team-minor-${tenants}`,
    client: async () => new AffinityAPIClient({ apiKey, baseUrl: 'https://affinity.test', fetch: globalFetch, shape, retry: { sleep: async () => undefined } }),
    files: {
      read: () => {
        throw new Error('no files here');
      },
    },
  });
}

const NO_CONSTRAINTS = { any: [] } as unknown as ResolveEntityInput['constraints'];
const MUTATION = {} as never;

describe('the attack\'s minor findings', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
    logged.length = 0;
  });

  it('a domain with a trailing dot finds the company holding it without, not the one holding its parent (M2)', async () => {
    const fake = new FakeAffinity();
    const app = fake.org({ name: 'Veltha App', domain: 'app.veltha.example' });
    fake.org({ name: 'Veltha', domain: 'veltha.example' });
    const match = await adapterOn(fake).resolveEntity({ recordType: 'Organization', record: { Name: 'Other', Domain: 'app.veltha.example.' }, candidates: [], constraints: NO_CONSTRAINTS });
    expect(match.candidates.map((c) => c.externalId)).toEqual([String(app.id)]);
  });

  it('a search, and a person Affinity refuses to create, log neither the name nor the email (M7)', async () => {
    const fake = new FakeAffinity();
    const adapter = adapterOn(fake);
    const real = global.fetch;
    global.fetch = (async (input: URL | string, init?: RequestInit) =>
      (init?.method ?? 'GET') === 'POST' ? new Response('{"message":"no"}', { status: 422 }) : real(input, init)) as typeof fetch;

    await adapter
      .createRecord({ recordType: 'Person', fields: { 'First name': 'Zelda', 'Last name': 'Quist', Email: 'zelda@quist.example' }, parentLinks: [], mutationContext: MUTATION })
      .catch(() => undefined);

    expect(fake.requests.some((r) => r.includes('zelda%40quist.example'))).toBe(true);
    const text = JSON.stringify(logged);
    expect(text).not.toContain('zelda');
    expect(text).not.toContain('Zelda');
    expect(text).not.toContain('Quist');
  });
});
