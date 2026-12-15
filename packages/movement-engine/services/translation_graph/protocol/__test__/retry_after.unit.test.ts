// A module's answer parsed by the real client path (`postRpc`, with the real wire schema): a
// `retryAfter` it cannot read costs the call a logged one second hold, never the module's whole
// answer; one it does not name holds nothing.

import { postRpc } from '../client';

const ANSWER = { ok: true, result: { id: 'rec-1' }, credentialUpdate: { name: 'work', fields: { token: 'rotated' } } };

async function throttledBy(retryAfter: Record<string, unknown>): Promise<{ result: unknown; update: unknown; holds: number[] }> {
  const fetchSpy = jest.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response(JSON.stringify({ ...ANSWER, ...retryAfter }), { status: 200 }));
  const holds: number[] = [];
  let update: unknown;
  try {
    const result = await postRpc({
      baseUrl: 'https://module.example/rpc',
      auth: {},
      teamId: 'team',
      method: 'read',
      cacheScopeId: 'c0ffee',
      params: {},
      onCredentialUpdate: async (u) => void (update = u),
      onThrottle: async (ms) => void holds.push(ms),
    });
    return { result, update, holds };
  } finally {
    fetchSpy.mockRestore();
  }
}

describe('a module answer\'s retryAfter, read by the real client path', () => {
  let warn: jest.SpyInstance;
  beforeEach(() => void (warn = jest.spyOn(console, 'warn').mockImplementation(() => undefined)));
  afterEach(() => warn.mockRestore());

  it.each([
    ['-1', { retryAfter: -1 }, [1000], 1],
    ['"5"', { retryAfter: '5' }, [1000], 1],
    ['an object', { retryAfter: { after: 5 } }, [1000], 1],
    ['1.5', { retryAfter: 1.5 }, [1500], 0],
    ['null', { retryAfter: null }, [], 0],
    ['absent', {}, [], 0],
  ])('%s: held as the shared table says, and the answer\'s other fields are kept', async (_name, retryAfter, holds, said) => {
    const read = await throttledBy(retryAfter);
    expect(read).toEqual({ result: { id: 'rec-1' }, update: ANSWER.credentialUpdate, holds });
    expect(warn).toHaveBeenCalledTimes(said);
  });
});
