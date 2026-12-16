// What a component's JavaScript has: timers that return a number (no `unref`),
// no `AbortController`, and the clock from `Date.now`. The client must work
// with only that, and its cache must give a right answer by the clock alone:
// a loaded copy lives across calls, but a timer only runs while a call does.

import { createSlackClient } from '../api_client';

const realSetTimeout = globalThis.setTimeout;
const realAbortController = globalThis.AbortController;

beforeEach(() => {
  Reflect.set(globalThis, 'setTimeout', (callback: () => void, ms?: number) => Number(realSetTimeout(callback, ms)));
  Reflect.set(globalThis, 'AbortController', undefined);
});

afterEach(() => {
  Reflect.set(globalThis, 'setTimeout', realSetTimeout);
  Reflect.set(globalThis, 'AbortController', realAbortController);
});

let tokens = 0;
const token = () => `xoxb-component-${(tokens += 1)}`;

describe('the client with a component\'s globals', () => {
  it('answers a read and ends a bounded read that is never answered', async () => {
    const answering = createSlackClient({ token: token(), fetch: async () => Response.json({ ok: true, user_id: 'UBOT' }) });
    await expect(answering.api.auth.test()).resolves.toMatchObject({ user_id: 'UBOT' });
    const hung = createSlackClient({ token: token(), fetch: () => new Promise<Response>(() => {}), lookup: { timeoutMs: 20, retries: 0, failureCacheMs: 0 } });
    await expect(hung.lookups.auth.test()).rejects.toMatchObject({ code: 'slack_webapi_request_error', message: expect.stringContaining('timeout of 20ms exceeded') });
  });

  it('keeps a read for its time by the clock, and asks again after it, with no timer to evict it', async () => {
    let now = 1_000_000;
    let asked = 0;
    const hostFetch: typeof fetch = async () => {
      asked += 1;
      return Response.json({ ok: true, channel: { id: 'C1' } });
    };
    const client = createSlackClient({ token: token(), fetch: hostFetch, retry: { now: () => now } });
    await client.api.conversations.info({ channel: 'C1' });
    now += 59_000;
    await client.api.conversations.info({ channel: 'C1' });
    expect(asked).toBe(1);
    now += 2_000;
    await client.api.conversations.info({ channel: 'C1' });
    expect(asked).toBe(2);
  });

  it('keeps a bounded failure for the time given, by the clock', async () => {
    let now = 5_000_000;
    let asked = 0;
    const hostFetch: typeof fetch = async () => {
      asked += 1;
      return new Response('down', { status: 500 });
    };
    const client = createSlackClient({ token: token(), fetch: hostFetch, lookup: { timeoutMs: 2000, retries: 0, failureCacheMs: 5000 }, retry: { now: () => now } });
    await expect(client.lookups.auth.test()).rejects.toMatchObject({ statusCode: 500 });
    now += 4_000;
    await expect(client.lookups.auth.test()).rejects.toMatchObject({ statusCode: 500 });
    expect(asked).toBe(1);
    now += 2_000;
    await expect(client.lookups.auth.test()).rejects.toMatchObject({ statusCode: 500 });
    expect(asked).toBe(2);
  });

  it('forgets entries nobody asked for again, so the cache does not grow without end', async () => {
    let now = 9_000_000;
    const hostFetch: typeof fetch = async () => Response.json({ ok: true, user: { id: 'U' } });
    const client = createSlackClient({ token: token(), fetch: hostFetch, retry: { now: () => now } });
    for (let user = 0; user < 20; user++) await client.api.users.info({ user: `U${user}` });
    now += 6 * 60_000;
    await client.api.users.info({ user: 'U-late' });
    expect(client.api.cacheSize()).toBe(1);
  });
});
