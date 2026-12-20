// The workspace's shape is kept per credential across a call's clients. What
// it keeps is bounded, and one call's host stop is never another call's answer.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { isLimitReached, LIMIT_REACHED_CODE } from 'module-kit/retry_fetch';

import { getAffinityClient, heldShapeCount, MAX_HELD_SHAPES } from '../api_client';

const whoami = { tenant: { id: 1, name: 'T', subdomain: 'acme' }, user: { id: 1, firstName: 'A', lastName: 'B', email: 'a@b.c' }, grant: { type: 't', scope: 's', createdAt: '2026-01-01' } };
const answering = (counter: { n: number }): typeof globalThis.fetch => async () => {
  counter.n++;
  return new Response(JSON.stringify(whoami), { status: 200, headers: { 'content-type': 'application/json' } });
};
const stopped: typeof globalThis.fetch = async () => {
  throw Object.assign(new Error('limit'), { code: LIMIT_REACHED_CODE });
};

describe('the cache of each credential\'s shape', () => {
  afterEach(() => jest.restoreAllMocks());

  it('holds at most the cap and drops the oldest credential first', async () => {
    const first = { n: 0 };
    await getAffinityClient('oldest', undefined, { fetch: answering(first) }).getWhoami();
    for (let i = 0; i < MAX_HELD_SHAPES + 5; i++) {
      await getAffinityClient(`key-${i}`, undefined, { fetch: answering({ n: 0 }) }).getWhoami();
    }
    expect(heldShapeCount()).toBeLessThanOrEqual(MAX_HELD_SHAPES);
    await getAffinityClient('oldest', undefined, { fetch: answering(first) }).getWhoami();
    expect(first.n).toBe(2);
  });

  it('keeps a credential that is used on every call when the cap is reached', async () => {
    const first = { n: 0 };
    await getAffinityClient('busy', undefined, { fetch: answering(first) }).getWhoami();
    for (let i = 0; i < MAX_HELD_SHAPES + 5; i++) {
      await getAffinityClient('busy', undefined, { fetch: answering(first) }).getWhoami();
      await getAffinityClient(`other-${i}`, undefined, { fetch: answering({ n: 0 }) }).getWhoami();
    }
    expect(first.n).toBe(1);
  });

  it('drops a credential whose entries are all past their time when the cache is next touched', async () => {
    const now = Date.now();
    await getAffinityClient('stale-key', undefined, { fetch: answering({ n: 0 }) }).getWhoami();
    jest.spyOn(Date, 'now').mockReturnValue(now + 6 * 60 * 1000);
    getAffinityClient('fresh-key', undefined, { fetch: answering({ n: 0 }) });
    expect(heldShapeCount()).toBe(1);
  });

  it('a waiter whose shared load ended in a host stop loads again under its own fetch', async () => {
    const own = { n: 0 };
    const first = getAffinityClient('shared-key', undefined, { fetch: stopped }).getWhoami();
    const second = getAffinityClient('shared-key', undefined, { fetch: answering(own) }).getWhoami();
    const firstError: unknown = await first.catch((e: unknown) => e);
    expect(isLimitReached(firstError)).toBe(true);
    await expect(second).resolves.toMatchObject({ tenant: { subdomain: 'acme' } });
    expect(own.n).toBe(1);
  });
});
