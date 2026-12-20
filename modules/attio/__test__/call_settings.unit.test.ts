jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

// The numbers of a call that fail or are kept by name: how many times one
// request is tried, how many names an upload is tried under, and how long what
// is read from Attio is kept. Today's number is each one's default; a value out
// of range fails by the setting's name.

import { AttioAdapter } from '../adapter';
import { AttioAPIClient } from '../api_client';
import { retryAttemptsFrom, schemaCacheSecondsFrom, uploadAttemptsFrom } from '../settings';
import { testHost } from './fake_host';

describe('the settings are read as whole numbers in their range', () => {
  it('gives today\'s numbers, and reads a given one', () => {
    expect([retryAttemptsFrom({}), uploadAttemptsFrom({}), schemaCacheSecondsFrom({})]).toEqual([5, 5, 600]);
    expect([retryAttemptsFrom({ retry_attempts: '2' }), uploadAttemptsFrom({ upload_attempts: '9' }), schemaCacheSecondsFrom({ schema_cache_seconds: '30' })]).toEqual([2, 9, 30]);
  });

  it.each([
    ['retry_attempts', '0', 'a whole number from 1 to 20'],
    ['retry_attempts', '21', 'a whole number from 1 to 20'],
    ['upload_attempts', '51', 'a whole number from 1 to 50'],
    ['schema_cache_seconds', '86401', 'a whole number from 1 to 86400'],
    ['schema_cache_seconds', '1.5', 'a whole number from 1 to 86400'],
  ])('refuses %s of %j by name', (name, value, wanted) => {
    const read = { retry_attempts: retryAttemptsFrom, upload_attempts: uploadAttemptsFrom, schema_cache_seconds: schemaCacheSecondsFrom }[name];
    expect(() => read?.({ [name]: value })).toThrow(`@lf/attio: the setting ${name} must be ${wanted}; it is "${value}".`);
  });
});

describe('retry_attempts', () => {
  const fetchMock = jest.fn();
  global.fetch = fetchMock as unknown as typeof fetch;
  beforeEach(() => {
    fetchMock.mockReset();
    // An answer that is not the shape asked for: read again, a read being safe to.
    fetchMock.mockImplementation(async () => new Response(JSON.stringify({ data: 'not a list' }), { status: 200 }));
    jest.useFakeTimers();
  });
  afterEach(() => jest.useRealTimers());

  const readLists = async (retryAttempts?: number) => {
    const client = new AttioAPIClient({ accessToken: 't', baseUrl: 'http://attio.test' }, { retry: { sleep: async () => undefined }, ...(retryAttempts !== undefined ? { retryAttempts: () => retryAttempts } : {}) });
    const failed = client.listLists().catch((error: unknown) => error);
    await jest.advanceTimersByTimeAsync(4_000_000);
    return failed;
  };

  it('stays 5 tries with no setting, and the failure names the setting', async () => {
    const failed = await readLists();
    expect(fetchMock).toHaveBeenCalledTimes(5);
    expect(failed).toMatchObject({ message: expect.stringContaining('(gave up after 5 tries; raise the setting retry_attempts)') });
  });

  it('is the setting when given', async () => {
    await readLists(2);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    fetchMock.mockClear();
    await readLists(7);
    expect(fetchMock).toHaveBeenCalledTimes(7);
  });
});

describe('schema_cache_seconds', () => {
  const later = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));
  const readFor = async (team: string, schemaCacheSeconds?: number) => {
    const adapter = new AttioAdapter({ ...testHost(team), ...(schemaCacheSeconds !== undefined ? { schemaCacheSeconds: () => schemaCacheSeconds } : {}) });
    const listObjects = jest.fn(async () => [{ id: 'obj-deals', name: 'Deals', singular: 'Deal', slug: 'deals' }]);
    Reflect.set(adapter, 'getApiClient', async () => ({ listObjects, listLists: async () => [] }));
    await adapter.listEntryPoints();
    await later(1200);
    await adapter.listEntryPoints();
    return listObjects.mock.calls.length;
  };

  it('stays 600: the objects are still kept after 1.2 seconds', async () => {
    expect(await readFor('team-cache-default')).toBe(1);
  });

  it('is the setting when given: with 1 second the objects are read again after 1.2', async () => {
    expect(await readFor('team-cache-one', 1)).toBe(2);
  });
});
