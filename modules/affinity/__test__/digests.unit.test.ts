// Two digests the module makes must not move: the credential's, which names
// the limiter key a credential's requests count in, and a webhook change's,
// which names the delivery so a redelivery runs once. A different change
// digest after an upgrade would run a redelivery twice. The values were
// computed with Node's `createHash` and `Buffer`, before the module moved to
// the module kit's hashing.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { installLimiter, MemoryLimiter } from 'movement-engine/public/limiter';
import { AffinityAPIClient } from '../api_client';
import { changeOf } from '../changes';

const BASE = 'https://affinity.test';
const KEY = 'key-é✓';

describe('the digests Affinity makes are the ones it made before', () => {
  const original = global.fetch;

  afterEach(() => {
    global.fetch = original;
    installLimiter(new MemoryLimiter({ random: () => 0 }));
  });

  it('a credential counts under the same limiter key, and signs in with the same header', async () => {
    const keys: string[] = [];
    const memory = new MemoryLimiter({ random: () => 0 });
    installLimiter({
      acquire: (request) => {
        keys.push(request.key);
        return memory.acquire(request);
      },
      release: (permit) => memory.release(permit),
      throttle: (input) => memory.throttle(input),
    });
    const headers: string[] = [];
    global.fetch = async (_url, init) => {
      headers.push(new Headers(init?.headers).get('Authorization') ?? '');
      return new Response('{}', { status: 200, headers: { 'content-type': 'application/json' } });
    };
    await new AffinityAPIClient({ apiKey: KEY, baseUrl: BASE }).fetch({ route: '/organizations/1', method: 'GET' });
    expect(keys).toEqual(['@lf/affinity|throttle|7c49a3ff9bc82678de0fe7949cb0af50']);
    expect(headers).toEqual(['Basic OmtleS3DqeKckw==']);
  });

  it('a webhook change is named by the same digest of its body', () => {
    const body = { id: 77, field_id: 103, list_entry_id: 13, value: 5, entity_type: 1, entity_id: 42, name: 'Café ✓' };
    const change = changeOf({ type: 'field_value.updated', body, sent_at: 1_790_000_000 });
    expect(change?.identity).toBe('field_value.updated:77:2b8220d31f07ea72');
  });
});
