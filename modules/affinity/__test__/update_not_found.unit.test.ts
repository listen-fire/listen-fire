// An update says "the record is gone" (and the engine then creates one) only
// when the read that first finds the record answers 404. A 404 on a later
// request of the same update (a parent person, a field value) is a failure of
// a record that exists: read as "gone", it made a duplicate.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { UPDATE_NOT_FOUND } from 'module-kit/adapter/not_found';

import { affinityAdapterPerCall, type AffinityAdapter } from '../adapter';
import { AffinityAPIClient } from '../api_client';
import { FakeAffinity } from './deal_sync_fixture';
import { globalFetch } from './global_fetch';

let tenants = 0;
function adapterOn(fake: FakeAffinity): AffinityAdapter {
  fake.install();
  tenants += 1;
  const apiKey = `not-found-${tenants}`;
  const shape = new Map();
  return affinityAdapterPerCall({
    tenant: `team-not-found-${tenants}`,
    client: async () => new AffinityAPIClient({ apiKey, baseUrl: 'https://affinity.test', fetch: globalFetch, shape, retry: { sleep: async () => undefined } }),
    files: {
      read: () => {
        throw new Error('no files here');
      },
    },
  });
}

/** The fake answers 404 to `method path`, as Affinity does for a record it no longer holds. */
function gone(method: string, path: string): void {
  const real = global.fetch;
  global.fetch = (async (input: URL | string, init?: RequestInit) => {
    if ((init?.method ?? 'GET') === method && new URL(String(input)).pathname === path) {
      return new Response('{"message":"not found"}', { status: 404 });
    }
    return real(input, init);
  }) as typeof fetch;
}

const MUTATION = {} as never;
const LINKEDIN = 320;
const posts = (fake: FakeAffinity, path: string) => fake.requests.filter((r) => r.startsWith(`POST ${path}`));

describe('an update of a record the judge picked (T1, T10)', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it('a company whose parent person answers 404 fails, and is not read as gone', async () => {
    const fake = new FakeAffinity();
    const veltha = fake.org({ name: 'Veltha', domain: 'veltha.test' });
    const adapter = adapterOn(fake);
    gone('GET', '/persons/77');

    const outcome = await adapter
      .updateRecord({
        recordType: 'Organization',
        externalId: String(veltha.id),
        fields: { Name: 'Velth' },
        parentLinks: [{ recordType: 'Person', externalId: '77', edgeName: 'Organizations' }],
        mutationContext: MUTATION,
      })
      .then(
        (result) => result,
        (e: unknown) => e,
      );

    expect(outcome).not.toEqual(UPDATE_NOT_FOUND);
    expect(outcome).toBeInstanceOf(Error);
    expect(posts(fake, '/organizations')).toEqual([]);
  });

  it('a company whose field value answers 404 fails, and is not read as gone', async () => {
    const fake = new FakeAffinity();
    const veltha = fake.org({ name: 'Veltha', domain: 'veltha.test' });
    const row = fake.value({ fieldId: 318, entityId: veltha.id, entityType: 1, value: { street_address: null, city: 'Paris', state: null, country: null, continent: null } });
    const adapter = adapterOn(fake);
    gone('PUT', `/field-values/${row.id}`);

    const outcome = await adapter
      .updateRecord({ recordType: 'Organization', externalId: String(veltha.id), fields: { HQ: { city: 'Berlin' } }, parentLinks: [], mutationContext: MUTATION })
      .then(
        (result) => result,
        (e: unknown) => e,
      );

    expect(outcome).not.toEqual(UPDATE_NOT_FOUND);
    expect(outcome).toBeInstanceOf(Error);
    expect(posts(fake, '/organizations')).toEqual([]);
  });

  it('a person whose field value answers 404 fails, and is not read as gone', async () => {
    const fake = new FakeAffinity();
    const ada = fake.person({ first: 'Ada', last: 'Byron' });
    const row = fake.value({ fieldId: LINKEDIN, entityId: ada.id, entityType: 0, value: 'https://l.test/old' });
    const adapter = adapterOn(fake);
    gone('PUT', `/field-values/${row.id}`);

    const outcome = await adapter
      .updateRecord({ recordType: 'Person', externalId: String(ada.id), fields: { 'LinkedIn URL': 'https://l.test/ada' }, parentLinks: [], mutationContext: MUTATION })
      .then(
        (result) => result,
        (e: unknown) => e,
      );

    expect(outcome).not.toEqual(UPDATE_NOT_FOUND);
    expect(outcome).toBeInstanceOf(Error);
    expect(posts(fake, '/persons')).toEqual([]);
  });

  it('a company the first read answers 404 for is gone', async () => {
    const fake = new FakeAffinity();
    const adapter = adapterOn(fake);
    await expect(
      adapter.updateRecord({ recordType: 'Organization', externalId: '4040', fields: { Name: 'Velth' }, parentLinks: [], mutationContext: MUTATION }),
    ).resolves.toEqual(UPDATE_NOT_FOUND);
  });

  it('a person the first read answers 404 for is gone', async () => {
    const fake = new FakeAffinity();
    const adapter = adapterOn(fake);
    await expect(
      adapter.updateRecord({ recordType: 'Person', externalId: '4040', fields: { 'First name': 'Ada' }, parentLinks: [], mutationContext: MUTATION }),
    ).resolves.toEqual(UPDATE_NOT_FOUND);
  });

  it.each([
    ['company', 'Organization', '/organizations', { Name: 'Velth' }],
    ['person', 'Person', '/persons', { 'First name': 'Ada' }],
  ])('a %s the first read answers 500 for, with 404 in the body, is not gone', async (_name, recordType, root, fields) => {
    const fake = new FakeAffinity();
    const record = recordType === 'Person' ? fake.person({ first: 'Ada', last: 'Byron' }) : fake.org({ name: 'Veltha', domain: 'veltha.test' });
    const adapter = adapterOn(fake);
    const real = global.fetch;
    global.fetch = (async (input: URL | string, init?: RequestInit) =>
      (init?.method ?? 'GET') === 'GET' && new URL(String(input)).pathname === `${root}/${record.id}`
        ? new Response('{"message":"upstream route 404 timed out"}', { status: 500 })
        : real(input, init)) as typeof fetch;

    const outcome = await adapter
      .updateRecord({ recordType, externalId: String(record.id), fields, parentLinks: [], mutationContext: MUTATION })
      .then(
        (result) => result,
        (e: unknown) => e,
      );

    expect(outcome).not.toEqual(UPDATE_NOT_FOUND);
    expect(outcome).toBeInstanceOf(Error);
    expect(posts(fake, root)).toEqual([]);
  });
});

// A read says "gone" only when Affinity answered 404. A server error whose body
// mentions 404 is a failure: read as gone, the engine created a second record
// or a change arrived with no record.
describe('a read of a record is gone only on the status 404', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  /** A GET of `path` answered 500 with a body that says 404. */
  function failingWith404InBody(path: string): void {
    const real = global.fetch;
    global.fetch = (async (input: URL | string, init?: RequestInit) =>
      (init?.method ?? 'GET') === 'GET' && new URL(String(input)).pathname === path
        ? new Response('{"message":"upstream route 404 timed out"}', { status: 500 })
        : real(input, init)) as typeof fetch;
  }

  it.each([
    ['company', 'Organization', '/organizations'],
    ['person', 'Person', '/persons'],
  ])('a %s read answered 500 with 404 in the body fails; answered 404 it is null', async (_name, recordType, root) => {
    const fake = new FakeAffinity();
    const record = recordType === 'Person' ? fake.person({ first: 'Ada', last: 'Byron' }) : fake.org({ name: 'Veltha', domain: 'veltha.test' });
    const adapter = adapterOn(fake);

    await expect(adapter.readRecord({ recordType, externalId: '4040', fieldIds: [] })).resolves.toBeNull();

    failingWith404InBody(`${root}/${record.id}`);
    await expect(adapter.readRecord({ recordType, externalId: String(record.id), fieldIds: [] })).rejects.toThrow(/500/);
  });

  it('an opportunity a change is about, read answered 500 with 404 in the body, fails the delivery; answered 404 the change carries no record', async () => {
    const fake = new FakeAffinity();
    const adapter = adapterOn(fake);
    const delivery = { type: 'opportunity.updated', body: { id: 700, name: 'Acme' }, sent_at: 1_790_000_000 };

    const gone = await adapter.preprocessInbound({ raw: delivery });
    expect(gone.arrivals[0]).toMatchObject({ parents: [null] });

    failingWith404InBody('/opportunities/700');
    await expect(adapter.preprocessInbound({ raw: delivery })).rejects.toThrow(/500/);
  });
});
