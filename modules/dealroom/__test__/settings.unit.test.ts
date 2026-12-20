// The numbers an install may change: pages of a poll, the retry wait, and the
// gap between requests. Each has today's number as its default; a value outside
// its range fails by name.

import { DealroomApiClient } from '../api_client';
import { pollDealroom } from '../poll';
import { DEFAULT_DEALROOM_SETTINGS, dealroomSettingsFrom, type DealroomSettings } from '../settings';

describe('dealroomSettingsFrom', () => {
  it('gives today\'s numbers when nothing is set', () => {
    expect(dealroomSettingsFrom({})).toEqual({ pollPages: 20, retryBudgetSeconds: 90, rateLimitWaitSeconds: 1, requestIntervalMs: 250 });
  });

  it('reads each setting', () => {
    expect(dealroomSettingsFrom({ poll_pages: '3', retry_budget_seconds: '10', rate_limit_wait_seconds: '2', request_interval_ms: '0' })).toEqual({
      pollPages: 3,
      retryBudgetSeconds: 10,
      rateLimitWaitSeconds: 2,
      requestIntervalMs: 0,
    });
  });

  it.each([
    ['poll_pages', '0'],
    ['poll_pages', '101'],
    ['retry_budget_seconds', '901'],
    ['rate_limit_wait_seconds', '0'],
    ['request_interval_ms', '60001'],
    ['request_interval_ms', '1.5'],
    ['request_interval_ms', 'fast'],
  ])('refuses %s of %j by name', (name, value) => {
    expect(() => dealroomSettingsFrom({ [name]: value })).toThrow(`Dealroom setting ${name}: a whole number from`);
  });
});

const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };
let keys = 0;

describe('poll_pages', () => {
  const roundOf = (n: number) => ({ id: n, created_utc: `2026-01-01T00:00:${String(n % 60).padStart(2, '0')}Z` });
  const pollWith = async (settings: DealroomSettings) => {
    let asked = 0;
    const client = {
      settings,
      searchFundingRounds: async () => {
        asked += 1;
        return { total: 100000, items: Array.from({ length: 100 }, (_, i) => roundOf(asked * 1000 + i)) };
      },
    } as unknown as DealroomApiClient;
    await pollDealroom(client, { edge: 'Funding Rounds', cursor: { createdAfter: 1 } } as never, 5_000_000_000_000).catch(() => undefined);
    return asked;
  };

  it('stays 20 pages a tick', async () => {
    expect(await pollWith(DEFAULT_DEALROOM_SETTINGS)).toBe(20);
  });

  it('is the setting when given', async () => {
    expect(await pollWith({ ...DEFAULT_DEALROOM_SETTINGS, pollPages: 3 })).toBe(3);
  });
});

describe('the retry numbers', () => {
  const clientOver = (settings: DealroomSettings | undefined, answer: () => Response) => {
    let sent = 0;
    const fetchImpl = (async () => {
      sent += 1;
      return answer();
    }) as typeof fetch;
    const client = new DealroomApiClient({ apiKey: `key-settings-${keys++}`, baseUrl: 'http://dealroom.test', fetch: fetchImpl, log, ...(settings !== undefined ? { settings } : {}) });
    return { client, sent: () => sent };
  };

  it('retry_budget_seconds: a wait Dealroom asks for past the budget fails the call, naming the setting', async () => {
    const { client, sent } = clientOver(
      { ...DEFAULT_DEALROOM_SETTINGS, retryBudgetSeconds: 2 },
      () => new Response('', { status: 429, headers: { 'retry-after': '30' } }),
    );
    await expect(client.searchCompanies({})).rejects.toThrow('(raise the setting retry_budget_seconds)');
    expect(sent()).toBe(1);
  });

  it('request_interval_ms: requests of one key are held that far apart', async () => {
    const { client } = clientOver({ ...DEFAULT_DEALROOM_SETTINGS, requestIntervalMs: 300 }, () => new Response(JSON.stringify({ total: 0, items: [] }), { status: 200 }));
    const started = Date.now();
    await client.searchCompanies({});
    await client.searchCompanies({});
    await client.searchCompanies({});
    expect(Date.now() - started).toBeGreaterThanOrEqual(580);
  });

  it('request_interval_ms 0 holds nothing', async () => {
    const { client } = clientOver({ ...DEFAULT_DEALROOM_SETTINGS, requestIntervalMs: 0 }, () => new Response(JSON.stringify({ total: 0, items: [] }), { status: 200 }));
    const started = Date.now();
    for (let i = 0; i < 5; i++) await client.searchCompanies({});
    expect(Date.now() - started).toBeLessThan(200);
  });

  it('rate_limit_wait_seconds: a 429 with no Retry-After waits that long, so a wait past the budget fails', async () => {
    const { client, sent } = clientOver(
      { ...DEFAULT_DEALROOM_SETTINGS, rateLimitWaitSeconds: 60, retryBudgetSeconds: 5 },
      () => new Response('', { status: 429 }),
    );
    await expect(client.searchCompanies({})).rejects.toThrow('(raise the setting retry_budget_seconds)');
    expect(sent()).toBe(1);
  });
});
