// A search for a match (by name, domain or email) reads Affinity's answer to
// its end, page by page, so a record that fits can sit on any page. Only a
// record that fits the rule exactly counts: Affinity's substring hits are only
// read. Past the install's `search_records` with more to come, the write
// refuses by name, as not applied, and creates nothing.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { writeFailureUnder, WRITE_NOT_APPLIED_CODE } from 'engine-contracts';
import type { ResolveEntityInput } from 'movement-engine/public/adapter';

import { affinityAdapterPerCall, type AffinityAdapter } from '../adapter';
import { AffinityAPIClient } from '../api_client';
import { DEFAULT_SEARCH_RECORDS, searchRecordsFrom } from '../settings';
import { FakeAffinity } from './deal_sync_fixture';
import { globalFetch } from './global_fetch';

let tenants = 0;
function adapterOn(fake: FakeAffinity, searchRecords?: number): AffinityAdapter {
  fake.install();
  tenants += 1;
  const apiKey = `search-${tenants}`;
  const shape = new Map();
  return affinityAdapterPerCall({
    tenant: `team-search-${tenants}`,
    client: async () =>
      new AffinityAPIClient({
        apiKey,
        baseUrl: 'https://affinity.test',
        fetch: globalFetch,
        shape,
        ...(searchRecords !== undefined ? { searchRecords: () => searchRecords } : {}),
      }),
    files: {
      read: () => {
        throw new Error('no files here');
      },
    },
  });
}

const MUTATION = {} as never;
const NO_CONSTRAINTS = { any: [] } as unknown as ResolveEntityInput['constraints'];

/** One run of `write crm-[:<recordType>]-> { fields }`, as the engine runs it. */
async function run(adapter: AffinityAdapter, recordType: string, fields: Record<string, unknown>): Promise<string> {
  const match = await adapter.resolveEntity({ recordType, record: fields, candidates: [], constraints: NO_CONSTRAINTS });
  const found = match.candidates[0];
  if (found) return found.externalId;
  return (await adapter.createRecord({ recordType, fields, parentLinks: [], mutationContext: MUTATION })).externalId;
}

const posts = (fake: FakeAffinity, path: string) => fake.requests.filter((r) => r === `POST ${path}`);

describe('a search for a match reads to its end', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it('the user\'s own company on page 3, behind global ones, is found by its name', async () => {
    const fake = new FakeAffinity();
    for (let i = 0; i < 1100; i++) fake.org({ name: `Atlas ${i}`, global: true });
    const atlas = fake.org({ name: 'Atlas' });
    const adapter = adapterOn(fake);

    await expect(run(adapter, 'Organization', { Name: 'Atlas' })).resolves.toBe(String(atlas.id));
    expect(posts(fake, '/organizations')).toEqual([]);
  });

  it('a second company of that name on page 3 refuses the write', async () => {
    const fake = new FakeAffinity();
    fake.org({ name: 'Atlas' });
    for (let i = 0; i < 1100; i++) fake.org({ name: `Atlas ${i}`, global: true });
    fake.org({ name: 'Atlas' });
    const adapter = adapterOn(fake);

    await expect(run(adapter, 'Organization', { Name: 'Atlas' })).rejects.toThrow(/2 organisations in Affinity are named "Atlas"/);
    expect(posts(fake, '/organizations')).toEqual([]);
  });

  it('ge.com among 600 records whose domain holds it as text finds the one that holds it', async () => {
    const fake = new FakeAffinity();
    for (let i = 0; i < 600; i++) fake.org({ name: `Orange ${i}`, domain: `orange${i}ge.com` });
    const ge = fake.org({ name: 'GE', domain: 'ge.com' });
    const adapter = adapterOn(fake);

    await expect(run(adapter, 'Organization', { Name: 'General Electric', Domain: 'ge.com' })).resolves.toBe(String(ge.id));
    expect(posts(fake, '/organizations')).toEqual([]);
  });

  it('a short email among 600 addresses that hold it as text finds the one who holds it', async () => {
    const fake = new FakeAffinity();
    for (let i = 0; i < 600; i++) fake.person({ first: 'Jo', last: `${i}`, email: `${i}jo@x.ai` });
    const jo = fake.person({ first: 'Jo', last: 'Short', email: 'jo@x.ai' });
    const adapter = adapterOn(fake);

    await expect(run(adapter, 'Person', { 'First name': 'Jo', Email: 'jo@x.ai' })).resolves.toBe(String(jo.id));
    expect(posts(fake, '/persons')).toEqual([]);
  });

  it('past search_records with more to come, the write refuses by name as not applied and creates nothing', async () => {
    const fake = new FakeAffinity();
    for (let i = 0; i < 1200; i++) fake.org({ name: `Atlas ${i}`, global: true });
    const adapter = adapterOn(fake, 2);

    const failure: unknown = await run(adapter, 'Organization', { Name: 'Atlas' }).then(
      () => undefined,
      (e: unknown) => e,
    );

    expect(writeFailureUnder(failure)?.code).toBe(WRITE_NOT_APPLIED_CODE);
    expect(failure).toMatchObject({
      message:
        'AffinityAdapter: the search of Affinity for "Atlas" could not be read to its end: it stopped after 500 records, ' +
        'the most the setting search_records allows (2), so the write cannot rule out a record further on that fits. Nothing was written. ' +
        'Name a narrower `unique by` (the Domain of a company, the Email of a person), or raise the setting: ' +
        'listen-fire connect @lf/affinity --setting search_records=4.',
    });
    expect(fake.requests.filter((r) => r.startsWith('GET /organizations?'))).toHaveLength(1);
    expect(posts(fake, '/organizations')).toEqual([]);
  });
});

describe('the search by email past search_records (I7)', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it('refuses by name as not applied and creates nothing', async () => {
    const fake = new FakeAffinity();
    for (let i = 0; i < 1200; i++) fake.person({ first: 'Jo', last: `${i}`, email: `${i}jo@x.ai` });
    const adapter = adapterOn(fake, 600);

    const failure: unknown = await run(adapter, 'Person', { 'First name': 'Jo', Email: 'jo@x.ai' }).then(
      () => undefined,
      (e: unknown) => e,
    );

    expect(writeFailureUnder(failure)?.code).toBe(WRITE_NOT_APPLIED_CODE);
    expect(failure).toMatchObject({ message: expect.stringContaining('the search of Affinity for "jo@x.ai" could not be read to its end: it stopped after 1000 records') });
    expect(posts(fake, '/persons')).toEqual([]);
  });
});

describe('the setting search_records', () => {
  it('is 5000 when not given', () => {
    expect(searchRecordsFrom({})).toBe(DEFAULT_SEARCH_RECORDS);
    expect(DEFAULT_SEARCH_RECORDS).toBe(5000);
  });

  it('takes any whole number from 1 up', () => {
    expect(searchRecordsFrom({ search_records: '1' })).toBe(1);
    expect(searchRecordsFrom({ search_records: '250000' })).toBe(250000);
  });

  it.each(['0', '-3', '2.5', 'many', ''])('refuses %j, naming the setting', (raw) => {
    expect(() => searchRecordsFrom({ search_records: raw })).toThrow(
      `@lf/affinity: the setting search_records must be a whole number, at least 1; it is ${JSON.stringify(raw)}.`,
    );
  });
});
