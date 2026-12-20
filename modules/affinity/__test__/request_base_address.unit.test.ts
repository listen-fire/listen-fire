// Every request the client sends starts with the address it was given (Affinity's
// own, `https://api.affinity.co`, unless a credential names another), whatever
// the method and whatever its arguments: the component may reach only that host.
// The request function and the page walker are not driven directly: they take a
// route, and every route the methods build begins with a slash.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { AffinityAPIClient } from '../api_client';

function recording(base?: string): { client: AffinityAPIClient; urls: string[] } {
  const urls: string[] = [];
  const fetch: typeof globalThis.fetch = async (input) => {
    urls.push(String(input));
    if (urls.length > 400) throw new Error('more than 400 requests');
    return new Response('{}', { status: 200, headers: { 'content-type': 'application/json' } });
  };
  return { client: new AffinityAPIClient({ apiKey: 'k', ...(base ? { baseUrl: base } : {}), fetch, retry: { sleep: async () => undefined } }), urls };
}

describe('every request starts with the base address', () => {
  it.each([
    ['Affinity\'s own address', undefined, 'https://api.affinity.co/'],
    ['the address a credential names', 'https://affinity.test', 'https://affinity.test/'],
  ])('through every client method, with %s', async (_label, base, expected) => {
    const { client, urls } = recording(base);
    const anything = { id: 1, listId: 2, listEntryId: 3, orgId: 4, term: 'x', search: 'x', field_id: 5, entity_id: 6, value: 'v' };
    const methods = Object.getOwnPropertyNames(AffinityAPIClient.prototype).filter((name) => name !== 'constructor' && name !== 'fetch' && name !== 'fetchAllPages' && typeof Reflect.get(client, name) === 'function');
    for (const name of methods) {
      await Promise.resolve(Reflect.apply(Reflect.get(client, name), client, [anything])).catch(() => undefined);
    }
    expect(urls.length).toBeGreaterThan(20);
    expect(urls.filter((url) => !url.startsWith(expected))).toEqual([]);
  });
});
