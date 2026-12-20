// Affinity answering 401 says the API key is refused: a read and a write both
// raise the kit's `CredentialRefusedError` (not retryable, and a write refused
// that way was not applied), with Affinity's own text kept and the remedy added.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { CredentialRefusedError } from 'module-kit/adapter_protocol';

import { AffinityAPIClient, getAffinityClient, heldShapeCount, MAX_HELD_SHAPES } from '../api_client';

const clientOver = (fetch: typeof globalThis.fetch) => new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch, retry: { sleep: async () => undefined } });
const refused: typeof globalThis.fetch = async () => new Response('bad key', { status: 401, statusText: 'Unauthorized' });
const REMEDY = 'Affinity refused the API key: reconnect the @lf/affinity credential.';

describe('a 401 from Affinity', () => {
  it('on a read is a refused credential, with the answer kept', async () => {
    const error: unknown = await clientOver(refused).getAllLists().catch((e: unknown) => e);
    expect(error).toBeInstanceOf(CredentialRefusedError);
    expect(error).toMatchObject({ message: `Affinity Error: 401 (Unauthorized): bad key. ${REMEDY}` });
  });

  it('on a write is a refused credential, with the answer kept', async () => {
    const error: unknown = await clientOver(refused).createNote({ organization_id: 3, content: 'hello' }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(CredentialRefusedError);
    expect(error).toMatchObject({ message: `Affinity Error: 401 (Unauthorized): bad key. ${REMEDY}` });
  });

  it('is sent once', async () => {
    let sent = 0;
    await clientOver(async () => {
      sent++;
      return new Response('bad key', { status: 401 });
    }).getAllLists().catch(() => undefined);
    expect(sent).toBe(1);
  });

  it('is not asked again by the next call on the same key for a few seconds, and then is', async () => {
    let sent = 0;
    const fetch: typeof globalThis.fetch = async () => {
      sent++;
      return new Response('bad key', { status: 401 });
    };
    const now = jest.spyOn(Date, 'now');
    now.mockReturnValue(1_000_000);
    const first: unknown = await getAffinityClient('refused-key', undefined, { fetch }).getAllLists().catch((e: unknown) => e);
    expect(first).toBeInstanceOf(CredentialRefusedError);
    const afterFirst = sent;
    const second: unknown = await getAffinityClient('refused-key', undefined, { fetch }).getAllLists().catch((e: unknown) => e);
    expect(second).toBe(first);
    expect(sent).toBe(afterFirst);
    now.mockReturnValue(1_000_000 + 60_000);
    await getAffinityClient('refused-key', undefined, { fetch }).getAllLists().catch(() => undefined);
    expect(sent).toBeGreaterThan(afterFirst);
    now.mockRestore();
  });

  it('is never answered to another key, another base address, or a key that spells the two together', async () => {
    const sent = { n: 0 };
    const fetch: typeof globalThis.fetch = async () => {
      sent.n++;
      return new Response('bad key', { status: 401 });
    };
    await getAffinityClient('shared-name', 'https://one.test', { fetch }).getAllLists().catch(() => undefined);
    for (const [key, base] of [['other-key', 'https://one.test'], ['shared-name', 'https://two.test'], ['shared-name', undefined], ['shared-name:https://one.test', undefined]] as const) {
      const before = sent.n;
      await getAffinityClient(key, base, { fetch }).getAllLists().catch(() => undefined);
      expect(sent.n).toBeGreaterThan(before);
    }
  });

  it('is held within the same cap as every other credential', async () => {
    const fetch: typeof globalThis.fetch = async () => new Response('bad key', { status: 401 });
    for (let i = 0; i < MAX_HELD_SHAPES + 5; i++) {
      await getAffinityClient(`refused-${i}`, undefined, { fetch }).getAllLists().catch(() => undefined);
    }
    expect(heldShapeCount()).toBeLessThanOrEqual(MAX_HELD_SHAPES);
  });
});
