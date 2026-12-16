jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { CredentialRefusedError } from 'module-kit/adapter_protocol';

import { AttioAPIClient } from '../api_client';

describe('a 401 from Attio', () => {
  const fetchMock = jest.fn();
  global.fetch = fetchMock as unknown as typeof fetch;
  const client = () => new AttioAPIClient({ accessToken: 't', baseUrl: 'http://attio.test' }, { retry: { sleep: async () => undefined, random: () => 1, baseDelayMs: 1 } });
  const refused = () => new Response('{"message":"Invalid token"}', { status: 401, statusText: 'Unauthorized' });

  beforeEach(() => fetchMock.mockReset());

  it('is the host\'s cue to refresh the credential, naming the module, on a read', async () => {
    fetchMock.mockResolvedValue(refused());
    const failure = await client().fetch({ route: '/v2/lists', method: 'GET' }).catch((e: unknown) => e);
    expect(failure).toBeInstanceOf(CredentialRefusedError);
    expect(failure).toMatchObject({ message: expect.stringContaining('@lf/attio') });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it('is the same on a write, sent once', async () => {
    fetchMock.mockResolvedValue(refused());
    const failure = await client().fetch({ route: '/v2/notes', method: 'POST', body: { data: {} } }).catch((e: unknown) => e);
    expect(failure).toBeInstanceOf(CredentialRefusedError);
    expect(failure).toMatchObject({ message: expect.stringContaining('@lf/attio') });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});
