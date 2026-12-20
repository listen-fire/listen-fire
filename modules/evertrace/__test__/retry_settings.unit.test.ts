// How long a request waits out a rate limit, as settings. Today's numbers are
// the defaults (60 seconds in all, 2 seconds when Evertrace names none); a
// request that gives up says the setting that raises the budget.

import { EvertraceApiClient } from '../api_client';
import { EVERTRACE_DEFAULT_SETTINGS, evertraceSettingsFrom } from '../settings';

const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };

describe('evertraceSettingsFrom', () => {
  it('gives today\'s numbers when nothing is set', () => {
    expect(evertraceSettingsFrom({})).toEqual({ listPages: 20, retryBudgetSeconds: 60, rateLimitWaitSeconds: 2 });
    expect(EVERTRACE_DEFAULT_SETTINGS).toEqual(evertraceSettingsFrom({}));
  });

  it('reads each setting', () => {
    expect(evertraceSettingsFrom({ retry_budget_seconds: '120', rate_limit_wait_seconds: '5' })).toMatchObject({ retryBudgetSeconds: 120, rateLimitWaitSeconds: 5 });
  });

  it.each([
    ['retry_budget_seconds', '0'],
    ['retry_budget_seconds', '901'],
    ['rate_limit_wait_seconds', '301'],
    ['rate_limit_wait_seconds', '1.5'],
    ['rate_limit_wait_seconds', 'slow'],
  ])('refuses %s of %j by name', (name, value) => {
    expect(() => evertraceSettingsFrom({ [name]: value })).toThrow(`Evertrace setting ${name}: a whole number from`);
  });
});

describe('the rate limit wait', () => {
  const limited = (retryAfter?: number): Response =>
    new Response('{}', { status: 429, headers: retryAfter === undefined ? {} : { 'retry-after': String(retryAfter) } });

  const clientOver = (settings: { retryBudgetSeconds: number; rateLimitWaitSeconds: number } | undefined, answer: (call: number) => Response) => {
    let sent = 0;
    const fetchImpl = (async () => {
      sent += 1;
      return answer(sent);
    }) as typeof fetch;
    return { client: new EvertraceApiClient({ apiKey: 'k', baseUrl: 'http://evertrace.test', fetch: fetchImpl, log, ...(settings !== undefined ? { settings } : {}) }), sent: () => sent };
  };

  it('stays 60 seconds in all: a wait of 61 fails the call at once, naming the setting', async () => {
    const { client, sent } = clientOver(undefined, () => limited(61));
    await expect(client.listLists()).rejects.toThrow('(raise the setting retry_budget_seconds)');
    expect(sent()).toBe(1);
  });

  it('raised to 120, the same wait of 61 seconds is waited out', async () => {
    jest.useFakeTimers();
    try {
      const { client, sent } = clientOver({ retryBudgetSeconds: 120, rateLimitWaitSeconds: 2 }, (call) => (call === 1 ? limited(61) : Response.json({ lists: [] })));
      const read = client.listLists().catch((error: unknown) => error);
      await jest.advanceTimersByTimeAsync(70_000);
      await read;
      expect(sent()).toBe(2);
    } finally {
      jest.useRealTimers();
    }
  });

  it('rate_limit_wait_seconds: a 429 naming no wait waits that long, so past the budget it fails', async () => {
    const { client, sent } = clientOver({ retryBudgetSeconds: 5, rateLimitWaitSeconds: 60 }, () => limited());
    await expect(client.listLists()).rejects.toThrow('(raise the setting retry_budget_seconds)');
    expect(sent()).toBe(1);
  });
});
