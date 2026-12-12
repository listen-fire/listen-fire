// What Stripe's client does when a read fails: every call is a GET, so each is
// sent again on a rate limit, a server error or a lost connection, up to four
// tries, waiting as long as Stripe's `Retry-After` says (clamped by the kit).
// Stripe states no wait in the body, so none is read there. Nothing here
// writes, so no request carries an idempotency key.

import { StripeClient } from '../api_client';

const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };

function scripted(answers: Array<Response | Error>) {
  const sent: Array<{ url: string; method: string | undefined }> = [];
  const waits: number[] = [];
  const fetchImpl = async (url: string | URL | Request, init?: RequestInit): Promise<Response> => {
    sent.push({ url: String(url), method: init?.method });
    const next = answers.shift();
    if (next === undefined) throw new Error('no answer scripted');
    if (next instanceof Error) throw next;
    return next;
  };
  const client = new StripeClient({
    apiKey: 'rk_test_retry',
    baseUrl: 'https://stripe.test',
    fetch: fetchImpl as typeof fetch,
    log,
    retry: { sleep: async (ms) => void waits.push(ms), random: () => 1 },
  });
  return { client, sent, waits };
}

const json = (status: number, body: unknown, headers: Record<string, string> = {}) => new Response(JSON.stringify(body), { status, headers });

describe('Stripe reads that fail', () => {
  it('sends a read again after a server error, and after a lost connection', async () => {
    const { client, sent, waits } = scripted([json(500, { error: { message: 'boom' } }), new TypeError('fetch failed'), json(200, { id: 'cus_1', object: 'customer' })]);
    expect(await client.getCustomer('cus_1')).toEqual({ id: 'cus_1', object: 'customer' });
    expect(sent.map((s) => s.method)).toEqual(['GET', 'GET', 'GET']);
    expect(waits).toHaveLength(2);
  });

  it('waits what Retry-After says on a rate limit, and nothing it reads from the body', async () => {
    const { client, waits } = scripted([json(429, { error: { message: 'slow down', retry_after: 90 } }, { 'retry-after': '3' }), json(200, { id: 'cus_1', object: 'customer' })]);
    await client.getCustomer('cus_1');
    expect(waits).toEqual([3000]);
  });

  it('gives up after four tries and says so', async () => {
    const { client, sent } = scripted([500, 500, 500, 500].map(() => json(500, { error: { message: 'down' } })));
    await expect(client.getCustomer('cus_1')).rejects.toThrow(/HTTP 500 after 4 attempts/);
    expect(sent).toHaveLength(4);
  });

  it('does not send a refused key again, and names the credential', async () => {
    const { client, sent } = scripted([json(401, { error: { message: 'Invalid API Key provided' } })]);
    await expect(client.getCustomer('cus_1')).rejects.toThrow(/apiKey of the @lf\/stripe credential/);
    expect(sent).toHaveLength(1);
  });
});
