// What the module makes from a credential and a delivery must not move: the
// header it signs in with, and a webhook change's digest, which names the
// delivery so a redelivery runs once. A different change
// digest after an upgrade would run a redelivery twice. The values were
// computed with Node's `createHash` and `Buffer`, before the module moved to
// the module kit's hashing.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { AffinityAPIClient } from '../api_client';
import { globalFetch } from './global_fetch';
import { changeOf } from '../changes';

const BASE = 'https://affinity.test';
const KEY = 'key-é✓';

describe('the digests Affinity makes are the ones it made before', () => {
  const original = global.fetch;

  afterEach(() => {
    global.fetch = original;
  });

  it('a credential signs in with the same header', async () => {
    const headers: string[] = [];
    global.fetch = async (_url, init) => {
      headers.push(new Headers(init?.headers).get('Authorization') ?? '');
      return new Response('{}', { status: 200, headers: { 'content-type': 'application/json' } });
    };
    await new AffinityAPIClient({ apiKey: KEY, baseUrl: BASE, fetch: globalFetch }).fetch({ route: '/organizations/1', method: 'GET' });
    expect(headers).toEqual(['Basic OmtleS3DqeKckw==']);
  });

  it('a webhook change is named by the same digest of its body', () => {
    const body = { id: 77, field_id: 103, list_entry_id: 13, value: 5, entity_type: 1, entity_id: 42, name: 'Café ✓' };
    const change = changeOf({ type: 'field_value.updated', body, sent_at: 1_790_000_000 });
    expect(change?.identity).toBe('field_value.updated:77:2b8220d31f07ea72');
  });
});
