// How the client authenticates and answers trouble: the key as UTF-8 base64, what is sent again, and the 503 that is a spent allowance.

import { DealroomApiClient, DealroomApiError, dealroomBasicAuthorization } from '../api_client';

const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };
let keyCount = 0;

function clientAnswering(...answers: Array<Response | Error>): { client: DealroomApiClient; calls: Array<{ url: string; method: string }> } {
  const calls: Array<{ url: string; method: string }> = [];
  const queue = [...answers];
  const fetchImpl = (async (url: string | URL | Request, init?: RequestInit) => {
    calls.push({ url: String(url), method: init?.method ?? 'GET' });
    const next = queue.shift();
    if (next === undefined) throw new Error('no answer left');
    if (next instanceof Error) throw next;
    return next;
  }) as typeof fetch;
  // A key of its own, so the pacing gate shared by a key does not carry between tests.
  return { client: new DealroomApiClient({ apiKey: `key-${keyCount++}`, baseUrl: 'http://dealroom.test', fetch: fetchImpl, log }), calls };
}

const page = (): Response => new Response(JSON.stringify({ total: 0, items: [] }), { status: 200 });

describe('dealroomBasicAuthorization', () => {
  it.each(['plain-key', 'clé-ü-日本語-🔑', ''])('encodes %j as Node does', (key) => {
    expect(dealroomBasicAuthorization(key)).toBe(`Basic ${Buffer.from(`${key}:`).toString('base64')}`);
  });
});

describe('DealroomApiClient trouble', () => {
  it('names the credential when the key is refused', async () => {
    const { client } = clientAnswering(new Response('', { status: 401 }));
    await expect(client.searchCompanies({})).rejects.toThrow('check the API key of the @lf/dealroom credential');
  });

  it('sends a search again after a 429, waiting as long as Retry-After says', async () => {
    const { client, calls } = clientAnswering(new Response('', { status: 429, headers: { 'retry-after': '0' } }), page());
    await client.searchCompanies({});
    expect(calls.map((c) => c.method)).toEqual(['POST', 'POST']);
  }, 15_000);

  it('sends a read again after a server error', async () => {
    const { client, calls } = clientAnswering(new Response('', { status: 500 }), page());
    await client.getCompany('1').catch(() => undefined);
    expect(calls).toHaveLength(2);
  }, 15_000);

  it('does not send again after 503, which is a spent allowance, and says so', async () => {
    const { client, calls } = clientAnswering(new Response('', { status: 503 }), page());
    const failed = await client.searchCompanies({}).catch((error: unknown) => error);
    expect(failed).toBeInstanceOf(DealroomApiError);
    expect(String(failed)).toContain('request limit exceeded');
    expect(calls).toHaveLength(1);
  });
});
