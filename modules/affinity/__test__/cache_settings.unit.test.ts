// The numbers that keep or drop what is read from Affinity, and the size of a
// page: how long the workspace's shape answers, how long a refused key does,
// how many credentials' shapes one process holds, and the records one request
// asks for. Today's number is each one's default; a value out of range fails by
// the setting's name.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { CredentialRefusedError } from 'module-kit/adapter_protocol';

import { AffinityAPIClient, getAffinityClient, heldShapeCount } from '../api_client';
import { heldShapesFrom, pageSizeFrom, refusedKeySecondsFrom, schemaCacheSecondsFrom } from '../settings';

describe('the settings are read as whole numbers in their range', () => {
  it('gives today\'s numbers, and reads a given one', () => {
    expect([schemaCacheSecondsFrom({}), refusedKeySecondsFrom({}), heldShapesFrom({}), pageSizeFrom({})]).toEqual([300, 10, 256, 500]);
    expect([schemaCacheSecondsFrom({ schema_cache_seconds: '60' }), refusedKeySecondsFrom({ refused_key_seconds: '0' }), heldShapesFrom({ held_shapes: '3' }), pageSizeFrom({ page_size: '50' })]).toEqual([60, 0, 3, 50]);
  });

  it.each([
    ['schema_cache_seconds', '0', 'a whole number from 1 to 86400'],
    ['schema_cache_seconds', '86401', 'a whole number from 1 to 86400'],
    ['refused_key_seconds', '3601', 'a whole number from 0 to 3600'],
    ['refused_key_seconds', '-1', 'a whole number from 0 to 3600'],
    ['held_shapes', '0', 'a whole number from 1 to 10000'],
    ['page_size', '501', 'a whole number from 1 to 500'],
    ['page_size', 'big', 'a whole number from 1 to 500'],
  ])('refuses %s of %j by name', (name, value, wanted) => {
    const read = { schema_cache_seconds: schemaCacheSecondsFrom, refused_key_seconds: refusedKeySecondsFrom, held_shapes: heldShapesFrom, page_size: pageSizeFrom }[name];
    expect(() => read?.({ [name]: value })).toThrow(`@lf/affinity: the setting ${name} must be ${wanted}; it is ${JSON.stringify(value)}.`);
  });
});

const whoami = { tenant: { id: 1, name: 'T', subdomain: 'acme' }, user: { id: 1, firstName: 'A', lastName: 'B', email: 'a@b.c' }, grant: { type: 't', scope: 's', createdAt: '2026-01-01' } };
const answering = (counter: { n: number }): typeof globalThis.fetch => async () => {
  counter.n++;
  return new Response(JSON.stringify(whoami), { status: 200, headers: { 'content-type': 'application/json' } });
};

describe('with a clock', () => {
  const now = jest.spyOn(Date, 'now');
  beforeEach(() => now.mockReturnValue(50_000_000));
  afterAll(() => now.mockRestore());

  it('schema_cache_seconds stays 300: the shape answers at 299 seconds and is read again at 301', async () => {
    const reads = { n: 0 };
    await getAffinityClient('ttl-default', undefined, { fetch: answering(reads) }).getWhoami();
    now.mockReturnValue(50_000_000 + 299_000);
    await getAffinityClient('ttl-default', undefined, { fetch: answering(reads) }).getWhoami();
    expect(reads.n).toBe(1);
    now.mockReturnValue(50_000_000 + 301_000);
    await getAffinityClient('ttl-default', undefined, { fetch: answering(reads) }).getWhoami();
    expect(reads.n).toBe(2);
  });

  it('schema_cache_seconds given as 60: the shape is read again after 61 seconds', async () => {
    const reads = { n: 0 };
    const options = { schemaCacheSeconds: () => 60 };
    await getAffinityClient('ttl-short', undefined, { fetch: answering(reads), ...options }).getWhoami();
    now.mockReturnValue(50_000_000 + 61_000);
    await getAffinityClient('ttl-short', undefined, { fetch: answering(reads), ...options }).getWhoami();
    expect(reads.n).toBe(2);
  });

  it('refused_key_seconds given as 120: a refused key is not asked again after 60 seconds, and is after 121', async () => {
    let sent = 0;
    const refused: typeof globalThis.fetch = async () => {
      sent++;
      return new Response('bad key', { status: 401 });
    };
    const options = { fetch: refused, refusedKeySeconds: () => 120 };
    const first: unknown = await getAffinityClient('refused-long', undefined, options).getAllLists().catch((e: unknown) => e);
    expect(first).toBeInstanceOf(CredentialRefusedError);
    const afterFirst = sent;
    now.mockReturnValue(50_000_000 + 60_000);
    await getAffinityClient('refused-long', undefined, options).getAllLists().catch(() => undefined);
    expect(sent).toBe(afterFirst);
    now.mockReturnValue(50_000_000 + 121_000);
    await getAffinityClient('refused-long', undefined, options).getAllLists().catch(() => undefined);
    expect(sent).toBeGreaterThan(afterFirst);
  });
});

describe('held_shapes', () => {
  it('given as 3: the process holds at most 3 credentials, and the oldest is read again', async () => {
    const first = { n: 0 };
    const options = { heldShapes: () => 3 };
    await getAffinityClient('held-oldest', undefined, { fetch: answering(first), ...options }).getWhoami();
    for (let i = 0; i < 5; i++) await getAffinityClient(`held-${i}`, undefined, { fetch: answering({ n: 0 }), ...options }).getWhoami();
    expect(heldShapeCount()).toBeLessThanOrEqual(3);
    await getAffinityClient('held-oldest', undefined, { fetch: answering(first), ...options }).getWhoami();
    expect(first.n).toBe(2);
  });
});

describe('page_size', () => {
  const requestedSizes = async (pageSize?: number) => {
    const sizes: string[] = [];
    const fetch: typeof globalThis.fetch = async (input) => {
      sizes.push(new URL(String(input)).searchParams.get('page_size') ?? '');
      return new Response(JSON.stringify({ organizations: [], next_page_token: null }), { status: 200, headers: { 'content-type': 'application/json' } });
    };
    const client = new AffinityAPIClient({ apiKey: 'page-size', baseUrl: 'https://affinity.test', fetch, shape: new Map(), retry: { sleep: async () => undefined }, ...(pageSize !== undefined ? { pageSize: () => pageSize } : {}) });
    await client.listOrganisations().catch(() => undefined);
    return sizes;
  };

  it('stays 500 with no setting', async () => {
    expect(await requestedSizes()).toEqual(['500']);
  });

  it('is the setting when given', async () => {
    expect(await requestedSizes(50)).toEqual(['50']);
  });
});
