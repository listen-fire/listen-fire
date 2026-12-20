// The exact name rules compare a person's first name and last name each on
// its own, an absent last name as empty, and every name after trimming and
// collapsing runs of white space. A person with a first name alone, or a
// company written with a trailing space, is found again rather than created
// again on every run.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import type { ResolveEntityInput } from 'movement-engine/public/adapter';

import { affinityAdapterPerCall, type AffinityAdapter } from '../adapter';
import { AffinityAPIClient } from '../api_client';
import { FakeAffinity } from './deal_sync_fixture';
import { globalFetch } from './global_fetch';

let tenants = 0;
function adapterOn(fake: FakeAffinity): AffinityAdapter {
  fake.install();
  tenants += 1;
  const apiKey = `names-${tenants}`;
  const shape = new Map();
  return affinityAdapterPerCall({
    tenant: `team-names-${tenants}`,
    client: async () => new AffinityAPIClient({ apiKey, baseUrl: 'https://affinity.test', fetch: globalFetch, shape }),
    files: {
      read: () => {
        throw new Error('no files here');
      },
    },
  });
}

const MUTATION = {} as never;
const NO_CONSTRAINTS = { any: [] } as unknown as ResolveEntityInput['constraints'];

/** One run of `write crm-[:<recordType>]-> { fields }`, as the engine runs it: the rules first, then a create when they find nothing. */
async function run(adapter: AffinityAdapter, recordType: string, fields: Record<string, unknown>): Promise<string> {
  const match = await adapter.resolveEntity({ recordType, record: fields, candidates: [], constraints: NO_CONSTRAINTS });
  const found = match.candidates[0];
  if (found) return found.externalId;
  return (await adapter.createRecord({ recordType, fields, parentLinks: [], mutationContext: MUTATION })).externalId;
}

const posts = (fake: FakeAffinity, path: string) => fake.requests.filter((r) => r === `POST ${path}`);

describe('names the rules compare', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it('a person with only a first name is found by it on the second run', async () => {
    const fake = new FakeAffinity();
    const adapter = adapterOn(fake);
    const first = await run(adapter, 'Person', { 'First name': 'Cher' });
    const second = await run(adapter, 'Person', { 'First name': 'Cher' });
    expect(second).toBe(first);
    expect(posts(fake, '/persons')).toHaveLength(1);
  });

  it('a person written with padding and a doubled space finds the person without them', async () => {
    const fake = new FakeAffinity();
    const ada = fake.person({ first: 'Ada', last: 'Byron King' });
    const adapter = adapterOn(fake);
    await expect(run(adapter, 'Person', { 'First name': ' Ada ', 'Last name': 'Byron  King ' })).resolves.toBe(String(ada.id));
    expect(posts(fake, '/persons')).toEqual([]);
  });

  it('a first name and a last name are compared each on its own, so the halves are not traded', async () => {
    const fake = new FakeAffinity();
    fake.person({ first: 'Ada Byron', last: 'King' });
    const adapter = adapterOn(fake);
    await run(adapter, 'Person', { 'First name': 'Ada', 'Last name': 'Byron King' });
    expect(posts(fake, '/persons')).toHaveLength(1);
  });

  it('case still counts in a person\'s name', async () => {
    const fake = new FakeAffinity();
    fake.person({ first: 'Ada', last: 'Byron' });
    const adapter = adapterOn(fake);
    await run(adapter, 'Person', { 'First name': 'ada', 'Last name': 'byron' });
    expect(posts(fake, '/persons')).toHaveLength(1);
  });

  it('"Acme " finds the company "Acme"', async () => {
    const fake = new FakeAffinity();
    const acme = fake.org({ name: 'Acme' });
    const adapter = adapterOn(fake);
    await expect(run(adapter, 'Organization', { Name: 'Acme ' })).resolves.toBe(String(acme.id));
    expect(posts(fake, '/organizations')).toEqual([]);
  });
});
