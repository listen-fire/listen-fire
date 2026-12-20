// Which Affinity requests the client sends again. The module kit's rule
// (`retryingFetch`, `resendsSafely`) decides: a read is sent again after a
// passing failure; a write only when Affinity refused it with a 429 or it never
// reached Affinity. A write answered 5xx may have been applied, so it fails
// with `WriteMayHaveAppliedError` and is not sent again.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { WriteMayHaveAppliedError } from 'module-kit/write_outcome';

import { AffinityAPIClient, AffinityMergedEntityError } from '../api_client';
import { makeAdapter } from '../testing';

const BASE = 'https://affinity.test';

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

/** A client over `answer`, retrying without waiting, with the global fetch made to fail so a request sent around the given fetch shows. */
function clientOver(answer: (n: number) => Response): { client: AffinityAPIClient; sent: () => number } {
  let sent = 0;
  const fetch: typeof globalThis.fetch = async () => answer(++sent);
  const client = new AffinityAPIClient({ apiKey: 'k', baseUrl: BASE, fetch, retry: { sleep: async () => undefined } });
  return { client, sent: () => sent };
}

describe('which Affinity requests are sent again', () => {
  const original = global.fetch;
  beforeEach(() => {
    global.fetch = async () => {
      throw new Error('the global fetch was used');
    };
  });
  afterEach(() => {
    global.fetch = original;
  });

  it('a GET answered 503 then 200 is sent twice', async () => {
    const { client, sent } = clientOver((n) => (n === 1 ? new Response('busy', { status: 503 }) : json({ id: 5, first_name: 'Ada' })));
    await expect(client.getPersonById(5)).resolves.toMatchObject({ id: 5 });
    expect(sent()).toBe(2);
  });

  it('a POST answered 500 is sent once and fails as a write that may have been applied', async () => {
    const { client, sent } = clientOver(() => new Response('oops', { status: 500 }));
    const write = client.createFieldValue({ field_id: 7, entity_id: 3, value: 'Seed' });
    await expect(write).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(sent()).toBe(1);
  });

  it('a 422 naming a merged record is not sent again', async () => {
    const { client, sent } = clientOver(() => new Response('organization_id: 3 no longer exists as it has been merged into 9', { status: 422 }));
    await expect(client.createFieldValue({ field_id: 7, entity_id: 3, value: 'Seed' })).rejects.toBeInstanceOf(AffinityMergedEntityError);
    expect(sent()).toBe(1);
  });

  it('a POST Affinity refused with a 429 is sent again', async () => {
    const { client, sent } = clientOver((n) => (n === 1 ? new Response('slow down', { status: 429, headers: { 'retry-after': '1' } }) : json({ id: 70, field_id: 7, entity_id: 3, value: 'Seed' })));
    await expect(client.createFieldValue({ field_id: 7, entity_id: 3, value: 'Seed' })).resolves.toBeNull();
    expect(sent()).toBe(2);
  });

  it('a field value write that may have been applied fails the record as one that may have been applied', async () => {
    const mayHave = new WriteMayHaveAppliedError('POST /field-values: HTTP 500; the write may have been applied, so it was not sent again');
    const { adapter } = makeAdapter({ fieldValueWriteError: mayHave });
    const write = adapter.createRecord({ recordType: 'Organization', fields: { Name: 'Acme', Employees: '250' }, mutationContext: {} as never });
    await expect(write).rejects.toThrow(/could not write field "Employees"/);
    await expect(write).rejects.toMatchObject({ cause: mayHave });
  });
});
