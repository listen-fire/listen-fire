// A write is several requests. Once one that changes data has landed, any
// failure after it leaves the write half done: it fails as "may have been
// applied", and its text says what landed. Before that, nothing changed.
//
// Each path with more than one data-changing request meets a failure on its
// second, each way a request can fail.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { writeFailureUnder, WRITE_MAY_HAVE_APPLIED_CODE, WRITE_NOT_APPLIED_CODE } from 'engine-contracts';
import { LIMIT_REACHED_CODE } from 'module-kit/retry_fetch';
import type { WriteInput } from 'movement-engine/public/adapter';

import { affinityAdapterPerCall, type AffinityAdapter } from '../adapter';
import { AffinityAPIClient } from '../api_client';
import { FakeAffinity, LIST_NAME } from './deal_sync_fixture';
import { globalFetch } from './global_fetch';

let tenants = 0;
function adapterOn(fake: FakeAffinity): AffinityAdapter {
  fake.install();
  tenants += 1;
  const apiKey = `landed-${tenants}`;
  const shape = new Map();
  return affinityAdapterPerCall({
    tenant: `team-landed-${tenants}`,
    client: async () => new AffinityAPIClient({ apiKey, baseUrl: 'https://affinity.test', fetch: globalFetch, shape, retry: { sleep: async () => undefined } }),
    files: {
      read: () => {
        throw new Error('no files here');
      },
    },
  });
}

/** How the second data-changing request fails. */
const WAYS: Array<[string, () => Promise<Response>]> = [
  ['Affinity refuses it (400)', async () => new Response('{"message":"bad value"}', { status: 400 })],
  ['the module\'s rate gate gives it no place', async () => Promise.reject(Object.assign(new Error('limit reached'), { code: LIMIT_REACHED_CODE }))],
  ['the host refuses to send it', async () => Promise.reject(new Error('listen-fire refused this request: the run\'s request total is spent'))],
  ['Affinity refuses the key (401)', async () => new Response('{"message":"bad key"}', { status: 401 })],
  ['Affinity times out (408)', async () => new Response('{"message":"timeout"}', { status: 408 })],
  ['the host stops the call', async () => Promise.reject(new Error('listen-fire stopped this request: the call is past its deadline'))],
];

/** The fake answers every request, but the `nth` data-changing one fails `way`. */
function failingWrite(fake: FakeAffinity, nth: number, way: () => Promise<Response>): void {
  const real = global.fetch;
  let writes = 0;
  global.fetch = (async (input: URL | string, init?: RequestInit) => {
    if ((init?.method ?? 'GET') !== 'GET' && ++writes === nth) return way();
    return real(input, init);
  }) as typeof fetch;
}

const MUTATION = {} as never;

const PATHS: Array<{ name: string; first: RegExp; seed: (fake: FakeAffinity) => (adapter: AffinityAdapter) => Promise<unknown> }> = [
  {
    name: 'a company created with a field',
    first: /POST \/organizations \(answered with id \d+\)/,
    seed: () => (adapter) => adapter.createRecord({ recordType: 'Organization', fields: { Name: 'Velth', HQ: { city: 'Berlin' } }, parentLinks: [], mutationContext: MUTATION }),
  },
  {
    name: 'a company created under a person (the employer link)',
    first: /POST \/organizations \(answered with id \d+\)/,
    seed: (fake) => {
      const person = fake.person({ first: 'Ada', last: 'Byron' });
      return (adapter) =>
        adapter.createRecord({
          recordType: 'Organization',
          fields: { Name: 'Velth' },
          parentLinks: [{ recordType: 'Person', externalId: String(person.id), edgeName: 'Organizations' }],
          mutationContext: MUTATION,
        } satisfies WriteInput);
    },
  },
  {
    name: 'a person created with a field',
    first: /POST \/persons \(answered with id \d+\)/,
    seed: () => (adapter) => adapter.createRecord({ recordType: 'Person', fields: { 'First name': 'Ada', 'Last name': 'Byron', 'LinkedIn URL': 'https://l.test/ada' }, parentLinks: [], mutationContext: MUTATION }),
  },
  {
    name: 'a list entry created with a field',
    first: /POST \/lists\/10\/list-entries on record \d+ \(answered with id \d+\)/,
    seed: (fake) => {
      const org = fake.org({ name: 'Veltha', domain: 'veltha.test' });
      return (adapter) =>
        adapter.createRecord({
          recordType: 'Organization List Entry',
          fields: { listName: LIST_NAME, Status: 'Current Dealflow' },
          parentLinks: [{ recordType: 'Organization', externalId: String(org.id), edgeName: 'List Entries' }],
          mutationContext: MUTATION,
        });
    },
  },
  {
    name: 'a company updated with a field and a person',
    first: /POST \/field-values on record \d+/,
    seed: (fake) => {
      const org = fake.org({ name: 'Veltha', domain: 'veltha.test' });
      const person = fake.person({ first: 'Ada', last: 'Byron' });
      return (adapter) =>
        adapter.updateRecord({
          recordType: 'Organization',
          externalId: String(org.id),
          fields: { HQ: { city: 'Berlin' } },
          parentLinks: [{ recordType: 'Person', externalId: String(person.id), edgeName: 'Organizations' }],
          mutationContext: MUTATION,
        });
    },
  },
];

describe('a write whose second data-changing request fails', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  describe.each(PATHS)('$name', ({ first, seed }) => {
    it.each(WAYS)('when %s, may have been applied and says what landed', async (_way, way) => {
      const fake = new FakeAffinity();
      const write = seed(fake);
      const adapter = adapterOn(fake);
      failingWrite(fake, 2, way);

      const failure: unknown = await write(adapter).then(
        () => undefined,
        (e: unknown) => e,
      );

      expect(writeFailureUnder(failure)?.code).toBe(WRITE_MAY_HAVE_APPLIED_CODE);
      const message = failure instanceof Error ? failure.message : '';
      expect(message).toContain('Before this failure Affinity had already done: ');
      expect(message).toMatch(first);
      expect(message).toContain('Look at those records in Affinity before running the write again.');
    });
  });
});

describe('a write whose first data-changing request fails', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it('when Affinity refuses it, nothing was applied', async () => {
    const fake = new FakeAffinity();
    const adapter = adapterOn(fake);
    failingWrite(fake, 1, WAYS[0][1]);
    const failure: unknown = await adapter
      .createRecord({ recordType: 'Organization', fields: { Name: 'Velth', HQ: { city: 'Berlin' } }, parentLinks: [], mutationContext: MUTATION })
      .then(
        () => undefined,
        (e: unknown) => e,
      );
    expect(writeFailureUnder(failure)?.code).toBe(WRITE_NOT_APPLIED_CODE);
    expect(fake.orgs.size).toBe(0);
  });

  it('a failure before any data-changing request was sent was not applied', async () => {
    const fake = new FakeAffinity();
    const adapter = adapterOn(fake);
    const failure: unknown = await adapter
      .createRecord({ recordType: 'Organization', fields: { Name: 'Velth', HQ: 'Berlin' }, parentLinks: [], mutationContext: MUTATION })
      .then(
        () => undefined,
        (e: unknown) => e,
      );
    expect(failure).toMatchObject({ message: expect.stringContaining('a location field takes a record') });
    expect(writeFailureUnder(failure)?.code).toBe(WRITE_NOT_APPLIED_CODE);
  });
});

describe('a read that fails after a request that changes data has landed', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it('may have been applied, and says what landed', async () => {
    const fake = new FakeAffinity();
    const adapter = adapterOn(fake);
    const real = global.fetch;
    let landed = false;
    global.fetch = (async (input: URL | string, init?: RequestInit) => {
      const method = init?.method ?? 'GET';
      if (landed && method === 'GET') return new Response('{"message":"unavailable"}', { status: 503 });
      const answer = await real(input, init);
      if (method !== 'GET') landed = true;
      return answer;
    }) as typeof fetch;

    const failure: unknown = await adapter
      .createRecord({ recordType: 'Organization', fields: { Name: 'Velth', HQ: { city: 'Berlin' } }, parentLinks: [], mutationContext: MUTATION })
      .then(
        () => undefined,
        (e: unknown) => e,
      );

    expect(fake.orgs.size).toBe(1);
    expect(writeFailureUnder(failure)?.code).toBe(WRITE_MAY_HAVE_APPLIED_CODE);
    const message = failure instanceof Error ? failure.message : '';
    expect(message).toContain('Before this failure Affinity had already done: ');
    expect(message).toMatch(/POST \/organizations \(answered with id \d+\)/);
  });
});
