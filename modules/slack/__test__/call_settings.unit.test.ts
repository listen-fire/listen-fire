// The numbers of a call that fail or rest by name, as settings: how long and how
// often a run's call sits out Slack's rate limit, how long a refused token is
// not sent again, and how long a read is kept. Each has today's number as its
// default; a value outside its range fails by the setting's name.

import { DEFAULT_SLACK_CALL_SETTINGS, callSettingsFrom, createSlackClient, type SlackCallSettings } from '../api_client';

let tokens = 0;
const token = () => `xoxb-call-settings-${(tokens += 1)}`;
const rateLimited = (seconds: number) => new Response('', { status: 429, headers: { 'retry-after': String(seconds) } });

describe('callSettingsFrom', () => {
  it('gives today\'s numbers when nothing is set', () => {
    expect(callSettingsFrom({})).toEqual({ rateLimitWaitSeconds: 120, rateLimitWaits: 3, refusedTokenSeconds: 30, cacheSeconds: 60 });
    expect(DEFAULT_SLACK_CALL_SETTINGS).toEqual(callSettingsFrom({}));
  });

  it('reads each setting', () => {
    expect(callSettingsFrom({ rate_limit_wait_seconds: '600', rate_limit_waits: '0', refused_token_seconds: '0', cache_seconds: '5' })).toEqual({
      rateLimitWaitSeconds: 600,
      rateLimitWaits: 0,
      refusedTokenSeconds: 0,
      cacheSeconds: 5,
    });
  });

  it.each([
    ['rate_limit_wait_seconds', '0'],
    ['rate_limit_wait_seconds', '3601'],
    ['rate_limit_waits', '21'],
    ['refused_token_seconds', '3601'],
    ['cache_seconds', '601'],
    ['cache_seconds', '1.5'],
    ['cache_seconds', 'a minute'],
    ['rate_limit_waits', '-1'],
  ])('refuses %s of %j by name', (name, value) => {
    expect(() => callSettingsFrom({ [name]: value })).toThrow(`the setting ${name} must be a whole number from`);
  });
});

function clientWith(calls: Partial<SlackCallSettings>, answer: (call: number) => Response, clock: { now: number }) {
  let sent = 0;
  const waits: number[] = [];
  const hostFetch: typeof fetch = async () => {
    sent += 1;
    return answer(sent);
  };
  const client = createSlackClient({
    token: token(),
    fetch: hostFetch,
    calls: { ...DEFAULT_SLACK_CALL_SETTINGS, ...calls },
    retry: { sleep: async (ms) => void waits.push(ms), now: () => clock.now, random: () => 0 },
  });
  return { client, sent: () => sent, waits };
}

describe('rate_limit_wait_seconds', () => {
  it('stays 120: a wait of 600 fails', async () => {
    const { client, waits } = clientWith({}, () => rateLimited(600), { now: 1 });
    await expect(client.api.conversations.history({ channel: 'C1' })).rejects.toMatchObject({ message: expect.stringContaining('waits at most 120 seconds (raise the setting rate_limit_wait_seconds)') });
    expect(waits).toEqual([]);
  });

  it('raised to 600, the same wait is sat out', async () => {
    const { client, waits } = clientWith({ rateLimitWaitSeconds: 600 }, (call) => (call === 1 ? rateLimited(600) : Response.json({ ok: true })), { now: 1 });
    await expect(client.api.conversations.history({ channel: 'C1' })).resolves.toMatchObject({ ok: true });
    expect(waits).toEqual([600_000]);
  });
});

describe('rate_limit_waits', () => {
  it('stays 3: the fourth rate limit fails', async () => {
    const { client, waits } = clientWith({}, () => rateLimited(1), { now: 1 });
    await expect(client.api.conversations.history({ channel: 'C1' })).rejects.toMatchObject({ message: expect.stringContaining('after 3 waits') });
    expect(waits).toHaveLength(3);
  });

  it('raised to 5, five waits are sat out', async () => {
    const { client, waits } = clientWith({ rateLimitWaits: 5 }, () => rateLimited(1), { now: 1 });
    await expect(client.api.conversations.history({ channel: 'C1' })).rejects.toMatchObject({ message: expect.stringContaining('after 5 waits (it now asked to wait 1 seconds); this module waits at most 5 times in one call (raise the setting rate_limit_waits)') });
    expect(waits).toHaveLength(5);
  });
});

describe('refused_token_seconds', () => {
  const refused = () => Response.json({ ok: false, error: 'invalid_auth' });

  it('stays 30: the token is sent again after 31 seconds', async () => {
    const clock = { now: 20_000_000 };
    const { client, sent } = clientWith({}, refused, clock);
    await client.api.auth.test().catch(() => undefined);
    clock.now += 31_000;
    await client.api.auth.test().catch(() => undefined);
    expect(sent()).toBe(2);
  });

  it('raised to 120, the token is not sent again after 31 seconds, and is after 121', async () => {
    const clock = { now: 20_000_000 };
    const { client, sent } = clientWith({ refusedTokenSeconds: 120 }, refused, clock);
    await client.api.auth.test().catch(() => undefined);
    clock.now += 31_000;
    await client.api.users.list({}).catch(() => undefined);
    expect(sent()).toBe(1);
    clock.now += 90_000;
    await client.api.users.list({}).catch(() => undefined);
    expect(sent()).toBe(2);
  });
});

describe('cache_seconds', () => {
  const profile = () => Response.json({ ok: true, user: { id: 'U1' } });

  it('stays 60: a channel read is asked again after 61 seconds, a profile is not', async () => {
    const clock = { now: 9_000_000 };
    const { client, sent } = clientWith({}, profile, clock);
    await client.api.conversations.info({ channel: 'C1' });
    await client.api.users.info({ user: 'U1' });
    clock.now += 61_000;
    await client.api.conversations.info({ channel: 'C1' });
    await client.api.users.info({ user: 'U1' });
    expect(sent()).toBe(3);
  });

  it('raised to 300, a channel read is still kept after 61 seconds', async () => {
    const clock = { now: 9_000_000 };
    const { client, sent } = clientWith({ cacheSeconds: 300 }, profile, clock);
    await client.api.conversations.info({ channel: 'C1' });
    clock.now += 61_000;
    await client.api.conversations.info({ channel: 'C1' });
    expect(sent()).toBe(1);
  });

  it('0 keeps nothing once the answer is in', async () => {
    const clock = { now: 9_000_000 };
    const { client, sent } = clientWith({ cacheSeconds: 0 }, profile, clock);
    await client.api.conversations.info({ channel: 'C1' });
    await client.api.conversations.info({ channel: 'C1' });
    expect(sent()).toBe(2);
  });
});
