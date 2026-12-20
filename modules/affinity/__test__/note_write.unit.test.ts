// What a note's create tells the caller when it fails: a refusal Affinity gave
// stays reported and answers null; the host ending the call and a write that
// may have been applied reach the caller.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { WriteMayHaveAppliedError } from 'module-kit/write_outcome';
import { isLimitReached, LIMIT_REACHED_CODE } from 'module-kit/retry_fetch';

import { AffinityAPIClient } from '../api_client';
import { reportAffinityWriteFailuresTo, type AffinityWriteFailure } from '../write_failures';

const BASE = 'https://affinity.test';
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

function clientOver(fetch: typeof globalThis.fetch): AffinityAPIClient {
  return new AffinityAPIClient({ apiKey: 'k', baseUrl: BASE, fetch, retry: { sleep: async () => undefined } });
}

const note = { organization_id: 3, content: 'hello' };

describe('creating a note', () => {
  let reported: AffinityWriteFailure[];
  beforeEach(() => {
    reported = [];
    reportAffinityWriteFailuresTo(async (failure) => {
      reported.push(failure);
    });
  });

  it('a note Affinity refuses with a 4xx is reported and answers null', async () => {
    const client = clientOver(async () => new Response('bad', { status: 400 }));
    await expect(client.createNote(note)).resolves.toBeNull();
    expect(reported).toHaveLength(1);
  });

  it('the host ending the call reaches the caller and is not reported as a refusal', async () => {
    const stop = Object.assign(new Error('limit'), { code: LIMIT_REACHED_CODE });
    const client = clientOver(async () => {
      throw stop;
    });
    const error: unknown = await client.createNote(note).catch((e: unknown) => e);
    expect(isLimitReached(error)).toBe(true);
    expect(reported).toHaveLength(0);
  });

  it('a note answered 500 reaches the caller as a write that may have been applied', async () => {
    const client = clientOver(async () => new Response('oops', { status: 500 }));
    await expect(client.createNote(note)).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(reported).toHaveLength(0);
  });

  it('a note created answers the note', async () => {
    const client = clientOver(async () => json({ id: 9, content: 'hello', created_at: '2026-01-01T00:00:00Z' }));
    await expect(client.createNote(note)).resolves.toMatchObject({ id: 9 });
  });
});
