// How the client answers a request that keeps failing: the error says whose API gave up.

import { GranolaClient } from '../api_client';

const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };

afterEach(() => jest.useRealTimers());

describe('GranolaClient when the retries are spent', () => {
  it('names Granola and the status', async () => {
    jest.useFakeTimers();
    const fetchImpl = (async () => new Response('down', { status: 500 })) as typeof fetch;
    const client = new GranolaClient({ apiKey: 'k', baseUrl: 'http://granola.test', fetch: fetchImpl, log });
    const failed = client.getNote('n1').catch((error: unknown) => error);
    await jest.advanceTimersByTimeAsync(20_000);
    const error = await failed;
    expect((error as Error).message).toMatch(/^Granola API 500: HTTP 500 after 4 attempts/);
  });

  it('names Granola when the connection never answers', async () => {
    jest.useFakeTimers();
    const fetchImpl = (async () => {
      throw Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) });
    }) as typeof fetch;
    const client = new GranolaClient({ apiKey: 'k', baseUrl: 'http://granola.test', fetch: fetchImpl, log });
    const failed = client.getNote('n1').catch((error: unknown) => error);
    await jest.advanceTimersByTimeAsync(20_000);
    expect(((await failed) as Error).message).toMatch(/^Granola API unreachable: network error \(fetch failed, ECONNREFUSED\) after 4 attempts/);
  });
});
