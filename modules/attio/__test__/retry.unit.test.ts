jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { HOST_CALL_ENDED, HOST_CALL_PAST_DEADLINE, WriteMayHaveAppliedError, declaredRequests } from 'module-kit';

import { AttioAPIClient } from '../api_client';
import packageJson from '../package.json';

describe('AttioAPIClient retries', () => {
  const fetchMock = jest.fn();
  global.fetch = fetchMock as unknown as typeof fetch;
  const waits: number[] = [];

  function client() {
    return new AttioAPIClient(
      { accessToken: 't', baseUrl: 'http://attio.test' },
      { retry: { sleep: async (ms) => void waits.push(ms), random: () => 1, baseDelayMs: 100 } },
    );
  }
  const ok = () => new Response(JSON.stringify({ data: [] }), { status: 200 });
  const get = (c: AttioAPIClient) => c.fetch({ route: '/v2/lists', method: 'GET' });

  beforeEach(() => {
    fetchMock.mockReset();
    waits.length = 0;
  });

  it('waits as long as Retry-After asked on a 429, not a fixed window', async () => {
    fetchMock
      .mockResolvedValueOnce(new Response('slow down', { status: 429, headers: { 'Retry-After': '1' } }))
      .mockResolvedValueOnce(ok());
    await get(client());
    expect(waits).toEqual([1000]);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it('honours an HTTP-date Retry-After', async () => {
    const date = new Date(Date.now() + 3000).toUTCString();
    fetchMock
      .mockResolvedValueOnce(new Response('', { status: 429, headers: { 'Retry-After': date } }))
      .mockResolvedValueOnce(ok());
    await get(client());
    expect(waits).toHaveLength(1);
    expect(waits[0]).toBeGreaterThan(1000);
    expect(waits[0]).toBeLessThanOrEqual(3000);
  });

  it('backs off exponentially on a 429 without Retry-After', async () => {
    fetchMock
      .mockResolvedValueOnce(new Response('', { status: 429 }))
      .mockResolvedValueOnce(new Response('', { status: 429 }))
      .mockResolvedValueOnce(ok());
    await get(client());
    expect(waits).toEqual([100, 200]);
  });

  it('retries a 503 promptly', async () => {
    fetchMock.mockResolvedValueOnce(new Response('', { status: 503 })).mockResolvedValueOnce(ok());
    await get(client());
    expect(waits).toEqual([100]);
  });

  it.each([HOST_CALL_PAST_DEADLINE, HOST_CALL_ENDED])('does not try a read again when the host says its call is over: %s', async (hostSays) => {
    fetchMock.mockRejectedValue(new Error(hostSays));
    await expect(get(client())).rejects.toThrow(hostSays);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  }, 3000);

  it('does not retry a deterministic 4xx', async () => {
    fetchMock.mockResolvedValue(new Response('nope', { status: 403 }));
    await expect(get(client())).rejects.toThrow(/Attio Error: 403/);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it('gives up after the transport retries without a second layer of waiting', async () => {
    fetchMock.mockImplementation(async () => new Response('', { status: 429 }));
    await expect(get(client())).rejects.toThrow(/HTTP 429 after 4 attempts/);
    expect(fetchMock).toHaveBeenCalledTimes(4);
  });

  it('a query sent as POST is sent again after a 500', async () => {
    fetchMock.mockResolvedValueOnce(new Response('', { status: 500 })).mockResolvedValueOnce(ok());
    await client().fetch({ route: '/v2/objects/people/records/query', method: 'POST', body: { limit: 1 } });
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(waits).toEqual([100]);
  });

  it('a create answered 500 is not sent again, by the transport or by the client\'s own retry', async () => {
    fetchMock.mockResolvedValue(new Response('', { status: 500 }));
    const error = await client().fetch({ route: '/v2/objects/people/records', method: 'POST', body: { data: { values: {} } } }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    expect((error as Error).message).toContain('POST /v2/objects/people/records: HTTP 500');
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(waits).toEqual([]);
  });

  it('the client\'s declared reads are package.json\'s', async () => {
    const reads = declaredRequests(packageJson).onlyReads ?? [];
    expect(reads.map(({ method, path }) => `${method} ${path}`)).toEqual([
      'POST /v2/objects/{object}/records/query',
      'POST /v2/lists/{list}/entries/query',
      'POST /v2/objects/records/search',
    ]);
    for (const read of reads) {
      fetchMock.mockReset();
      fetchMock.mockResolvedValueOnce(new Response('', { status: 500 })).mockResolvedValueOnce(ok());
      await client().fetch({ route: read.path.replace(/\{[^}]+\}/g, 'x'), method: read.method, body: {} });
      expect(fetchMock).toHaveBeenCalledTimes(2);
    }
  });
});
