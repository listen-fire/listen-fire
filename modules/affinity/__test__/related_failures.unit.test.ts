// `getRelated` walks the records a position names. A record Affinity says is
// gone, merged or forbidden is left out of the answer; any other failure fails
// the read, so a server error does not silently drop records.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { makeStablePosition } from 'movement-engine/public/catalog';

import { CredentialRefusedError } from 'module-kit/adapter_protocol';

import { AffinityAdapter } from '../adapter';
import { AffinityAPIClient } from '../api_client';
import { loadPerListTypes } from '../schema_catalog';

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

function adapterAnswering(organization: () => Response): AffinityAdapter {
  const fetch: typeof globalThis.fetch = async (input) => {
    const path = new URL(String(input)).pathname;
    if (path === '/lists') return json([{ id: 5, name: 'Hot Leads', type: 1 }]);
    if (path === '/organizations/42') return organization();
    return json([]);
  };
  const client = new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch, retry: { sleep: async () => undefined } });
  return new AffinityAdapter({
    tenant: 'team-related',
    client: async () => client,
    files: {
      read: () => {
        throw new Error('unused');
      },
    },
  });
}

const entry = makeStablePosition({
  adapterType: 'affinity',
  recordType: 'List Entry — Hot Leads',
  recordId: '13',
  data: { list_entry_id: 13, entity_type: 1, entity_id: 42 },
});
const read = (adapter: AffinityAdapter) => adapter.getRelated({ position: entry, fieldId: 'Organization', direction: 'outgoing' });

describe('getRelated and a record that cannot be read', () => {
  it('a record Affinity answers 404 for is left out', async () => {
    await expect(read(adapterAnswering(() => new Response('gone', { status: 404 })))).resolves.toEqual([]);
  });

  it('a record Affinity answers 403 for is left out', async () => {
    await expect(read(adapterAnswering(() => new Response('forbidden', { status: 403 })))).resolves.toEqual([]);
  });

  it('a record Affinity says was merged into another is left out', async () => {
    const merged = () => new Response('organization_id: 42 no longer exists as it has been merged into 43', { status: 422 });
    await expect(read(adapterAnswering(merged))).resolves.toEqual([]);
  });

  it('a record read the host ended fails the read', async () => {
    const stopped = () => {
      throw Object.assign(new Error('limit'), { code: 'LF_LIMIT_REACHED' });
    };
    await expect(read(adapterAnswering(stopped))).rejects.toBeDefined();
  });

  it('a record Affinity answers 503 for fails the read', async () => {
    await expect(read(adapterAnswering(() => new Response('busy', { status: 503 })))).rejects.toThrow(/503/);
  });

  it('a record whose answer cannot be read fails the read', async () => {
    await expect(read(adapterAnswering(() => new Response('<html>', { status: 200 })))).rejects.toThrow();
  });

  it('a record found is answered', async () => {
    const related = await read(adapterAnswering(() => json({ id: 42, name: 'Acme' })));
    expect(related).toHaveLength(1);
  });
});

describe('the catalog of lists and the host ending the call', () => {
  const stopped: typeof globalThis.fetch = async () => {
    throw Object.assign(new Error('limit'), { code: 'LF_LIMIT_REACHED' });
  };
  const client = new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch: stopped, retry: { sleep: async () => undefined } });

  it('a list read the host ended is not an empty list', async () => {
    await expect(loadPerListTypes({ client, teamId: 't' })).rejects.toBeDefined();
  });

  it('a list read Affinity refuses the key for is not an empty list', async () => {
    const refusedKey = new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch: async () => new Response('no', { status: 401 }), retry: { sleep: async () => undefined } });
    await expect(loadPerListTypes({ client: refusedKey, teamId: 't' })).rejects.toBeInstanceOf(CredentialRefusedError);
  });

  it('a list read that fails otherwise is an empty list', async () => {
    const refused = new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch: async () => new Response('no', { status: 404 }), retry: { sleep: async () => undefined } });
    await expect(loadPerListTypes({ client: refused, teamId: 't' })).resolves.toEqual(new Map());
  });
});
