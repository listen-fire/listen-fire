// A note with no content, and a file write with no file, wrote nothing and
// reported success. Each fails by name as not applied, and nothing is sent.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { writeFailureUnder, WRITE_NOT_APPLIED_CODE } from 'engine-contracts';

import { affinityAdapterPerCall, type AffinityAdapter } from '../adapter';
import { AffinityAPIClient } from '../api_client';
import { FakeAffinity } from './deal_sync_fixture';
import { globalFetch } from './global_fetch';

let tenants = 0;
function adapterOn(fake: FakeAffinity): AffinityAdapter {
  fake.install();
  tenants += 1;
  const apiKey = `empty-${tenants}`;
  const shape = new Map();
  return affinityAdapterPerCall({
    tenant: `team-empty-${tenants}`,
    client: async () => new AffinityAPIClient({ apiKey, baseUrl: 'https://affinity.test', fetch: globalFetch, shape }),
    files: {
      read: () => {
        throw new Error('no files here');
      },
    },
  });
}

const MUTATION = {} as never;
const sent = (fake: FakeAffinity) => fake.requests.filter((r) => !r.startsWith('GET '));

describe('a note or a file that carries nothing', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it.each([
    ['empty', ''],
    ['only white space', '  \n '],
  ])('a note whose content is %s fails as not applied', async (_case, content) => {
    const fake = new FakeAffinity();
    const acme = fake.org({ name: 'Acme' });
    const write = adapterOn(fake).createRecord({
      recordType: 'Note',
      fields: { Content: content },
      parentLinks: [{ recordType: 'Organization', externalId: String(acme.id), edgeName: 'Notes' }],
      mutationContext: MUTATION,
    });
    const failure: unknown = await write.then(
      () => undefined,
      (e: unknown) => e,
    );
    expect(failure).toMatchObject({ message: "AffinityAdapter.createNote: the note's Content is empty, so no note was written. Give the note its Content." });
    expect(writeFailureUnder(failure)?.code).toBe(WRITE_NOT_APPLIED_CODE);
    expect(sent(fake)).toEqual([]);
  });

  it('a file write with no file fails as not applied', async () => {
    const fake = new FakeAffinity();
    const acme = fake.org({ name: 'Acme' });
    const write = adapterOn(fake).createRecord({
      recordType: 'File',
      fields: {},
      parentLinks: [{ recordType: 'Organization', externalId: String(acme.id), edgeName: 'Files' }],
      mutationContext: MUTATION,
    });
    const failure: unknown = await write.then(
      () => undefined,
      (e: unknown) => e,
    );
    expect(failure).toMatchObject({ message: 'AffinityAdapter.createFile: the write gives no File, so nothing was uploaded. Give the write its File.' });
    expect(writeFailureUnder(failure)?.code).toBe(WRITE_NOT_APPLIED_CODE);
    expect(sent(fake)).toEqual([]);
  });
});
