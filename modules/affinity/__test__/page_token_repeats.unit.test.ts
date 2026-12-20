// A page token Affinity gives a second time in one read leads back to pages
// already read. The search pages are remembered for the call, so the loop
// would send no request and run until the call's deadline (T5). The read
// fails by name instead.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { AffinityAPIClient } from '../api_client';
import { CallMemo } from '../call_memo';

/** Affinity answering every page of `route` with one record and the same token
 *  behind it; after ten requests it ends, so a read that does not stop on the
 *  token still ends. */
function repeating(route: string, key: string): { client: AffinityAPIClient; requests: () => number } {
  let requests = 0;
  const fetch: typeof globalThis.fetch = async (input) => {
    requests += 1;
    if (new URL(String(input)).pathname !== route) throw new Error(`unexpected ${String(input)}`);
    return new Response(JSON.stringify({ [key]: [{ id: requests, name: 'x', first_name: 'x' }], next_page_token: requests < 10 ? 'again' : null }), { status: 200, headers: { 'content-type': 'application/json' } });
  };
  return { client: new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch }), requests: () => requests };
}

/** A page already read is answered from the call's memory with no request and no timer, so a read
 *  that does not stop on a repeated token would never end and would starve the test runner's
 *  own timeout. The memory answers at most this many reads, then the test fails. */
const MEMORY_READS_BOUND = 100;

describe('a page token Affinity gives twice', () => {
  beforeEach(() => {
    const read = CallMemo.prototype.read;
    let reads = 0;
    jest.spyOn(CallMemo.prototype, 'read').mockImplementation(function <T>(this: CallMemo, key: string, load: () => Promise<T>) {
      reads += 1;
      if (reads > MEMORY_READS_BOUND) throw new Error(`the read did not stop on a repeated page token: ${reads} reads of the call's memory`);
      return read.call(this, key, load);
    });
  });
  afterEach(() => jest.restoreAllMocks());

  it('stops a search for a match, by name', async () => {
    const { client, requests } = repeating('/organizations', 'organizations');
    await expect(client.findManyOrganisations({ search: 'x', includeGlobal: true })).rejects.toThrow(
      'AffinityAdapter: Affinity gave the same page token twice while reading the search for "x", so the read would never end; it was stopped after 2 records.',
    );
    expect(requests()).toBe(2);
  });

  it('stops a read narrowed by a term, by name', async () => {
    const { client } = repeating('/persons', 'persons');
    await expect(client.listPersons({ term: 'x' })).rejects.toThrow(
      'AffinityAdapter: Affinity gave the same page token twice while reading the persons that hold "x", so the read would never end; it was stopped after 2 records.',
    );
  });

  it('stops a read of a whole collection, by name', async () => {
    const { client } = repeating('/opportunities', 'opportunities');
    await expect(client.listOpportunities()).rejects.toThrow('AffinityAdapter: Affinity gave the same page token twice while reading /opportunities');
  });
});
