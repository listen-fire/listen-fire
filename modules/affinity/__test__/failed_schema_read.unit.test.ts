// A schema read that failed after its retries is not asked again in the same
// call: the catalog reads the workspace's lists from several places, and each
// would otherwise spend its own retries on a server that is down. The next call
// asks again.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { AffinityAPIClient } from '../api_client';

function down(counter: { n: number }): typeof globalThis.fetch {
  return async () => {
    counter.n++;
    return new Response('down', { status: 503 });
  };
}

const clientOver = (fetch: typeof globalThis.fetch) => new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch, retry: { sleep: async () => undefined } });

describe('a schema read that failed', () => {
  it('is not sent again by the same call', async () => {
    const sent = { n: 0 };
    const client = clientOver(down(sent));
    const first: unknown = await client.getAllLists().catch((e: unknown) => e);
    const afterFirst = sent.n;
    expect(first).toBeInstanceOf(Error);
    const second: unknown = await client.getAllLists().catch((e: unknown) => e);
    expect(second).toBe(first);
    expect(sent.n).toBe(afterFirst);
  });

  it('is asked again by the next call', async () => {
    const sent = { n: 0 };
    await clientOver(down(sent)).getAllLists().catch(() => undefined);
    const afterFirst = sent.n;
    await clientOver(down(sent)).getAllLists().catch(() => undefined);
    expect(sent.n).toBeGreaterThan(afterFirst);
  });
});
