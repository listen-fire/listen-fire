// How the client answers trouble: what is sent again, and what a refused write says.

import { EvertraceApiClient, EvertraceApiError } from '../api_client';

const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };

function clientAnswering(...answers: Array<Response | Error>): { client: EvertraceApiClient; calls: Array<{ url: string; method: string }> } {
  const calls: Array<{ url: string; method: string }> = [];
  const queue = [...answers];
  const fetchImpl = (async (url: string | URL | Request, init?: RequestInit) => {
    calls.push({ url: String(url), method: init?.method ?? 'GET' });
    const next = queue.shift();
    if (next === undefined) throw new Error('no answer left');
    if (next instanceof Error) throw next;
    return next;
  }) as typeof fetch;
  return { client: new EvertraceApiClient({ apiKey: 'k', baseUrl: 'http://evertrace.test', fetch: fetchImpl, log }), calls };
}

const answer = (status: number, body = ''): Response => new Response(status === 401 ? null : body, { status });

describe('EvertraceApiClient trouble', () => {
  it('names the credential when the key is refused', async () => {
    const { client } = clientAnswering(answer(401));
    await expect(client.listSearches()).rejects.toThrow('check the API key of the @lf/evertrace credential');
  });

  it('says a refused write was not applied, and a refused read nothing of the kind', async () => {
    const write = clientAnswering(answer(422, 'bad'));
    const failed = await write.client.createList({ name: 'x', accesses: [] }).catch((error: unknown) => error);
    expect(failed).toBeInstanceOf(EvertraceApiError);
    expect(Reflect.get(failed as object, 'writeOutcome')).toBe('not_applied');

    const read = clientAnswering(answer(422, 'bad'));
    const refused = await read.client.listSignals({}).catch((error: unknown) => error);
    expect(Reflect.get(refused as object, 'writeOutcome')).toBeUndefined();
  });

  it('sends a read again after a server error, as a read cannot apply twice, and a signal query sent as POST counts as a read', async () => {
    const { client, calls } = clientAnswering(answer(500), new Response(JSON.stringify({ data: [], meta: { page: 1, limit: 100 } }), { status: 200 }));
    await client.listSignals({ filter: {}, page: 1, limit: 100 });
    expect(calls.map((c) => c.method)).toEqual(['POST', 'POST']);
  }, 15_000);

  it('does not send a write again after a server error', async () => {
    const { client, calls } = clientAnswering(answer(500), new Response('{}', { status: 200 }));
    await expect(client.createList({ name: 'x', accesses: [] })).rejects.toThrow('may have been applied');
    expect(calls).toHaveLength(1);
  });
});
