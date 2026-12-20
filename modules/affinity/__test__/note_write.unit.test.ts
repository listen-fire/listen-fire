// What a note's create tells the caller when it fails: every failure reaches
// the caller; a refusal is a write that was not applied, with Affinity's message.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';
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

  it.each([400, 422])('a note whose own content Affinity refuses with %i fails the write as not applied, with the message kept', async (status) => {
    const client = clientOver(async () => new Response('content is too long', { status }));
    const error: unknown = await client.createNote(note).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).toMatchObject({ message: expect.stringContaining('content is too long'), status });
    expect(reported).toHaveLength(0);
  });

  it('a note whose parent was merged away fails the write as not applied, with the message kept', async () => {
    const client = clientOver(async () => new Response('organization_id: 3 no longer exists as it has been merged into 8', { status: 422 }));
    const error: unknown = await client.createNote(note).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).toMatchObject({ message: expect.stringMatching(/^Affinity Error: 422: Affinity entity organization_id 3 has been merged into 8/), status: 422 });
    expect(reported).toHaveLength(0);
  });

  it.each([403, 404, 409])('a note refused with %i fails the write and is not reported as a lost note', async (status) => {
    const client = clientOver(async () => new Response('no', { status }));
    const error: unknown = await client.createNote(note).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).toMatchObject({ status });
    expect(reported).toHaveLength(0);
  });

  it('a note answered 429 until its retries are spent fails the write', async () => {
    const client = clientOver(async () => new Response('slow down', { status: 429 }));
    await expect(client.createNote(note)).rejects.toBeInstanceOf(WriteNotAppliedError);
    expect(reported).toHaveLength(0);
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

  it('a note whose answer cannot be read reaches the caller as a write that may have been applied', async () => {
    const client = clientOver(async () => new Response('not json', { status: 200 }));
    await expect(client.createNote(note)).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(reported).toHaveLength(0);
  });

  it('a 4xx on a write is a write that was not applied, with the vendor message kept', async () => {
    const client = clientOver(async () => new Response('field is wrong', { status: 400 }));
    const error: unknown = await client.createFieldValue({ field_id: 7, entity_id: 3, value: 'x' }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).toMatchObject({ message: expect.stringContaining('field is wrong'), status: 400 });
  });

  it.each([
    [408, WriteMayHaveAppliedError],
    [409, WriteNotAppliedError],
    [422, WriteNotAppliedError],
    [429, WriteNotAppliedError],
  ])('a field value write answered %i is read as %p', async (status, outcome) => {
    const client = clientOver(async () => new Response('answer', { status }));
    const error: unknown = await client.createFieldValue({ field_id: 7, entity_id: 3, value: 'x' }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(outcome);
    expect(error).toMatchObject({ status });
  });

  it('a delete refused with a 4xx is a write that was not applied', async () => {
    const client = clientOver(async () => new Response('gone', { status: 404 }));
    await expect(client.deleteNote(5)).rejects.toBeInstanceOf(WriteNotAppliedError);
  });

  it('a read keeps its plain error', async () => {
    const client = clientOver(async () => new Response('nope', { status: 404 }));
    const error: unknown = await client.getPersonById(5).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(Error);
    expect(error).not.toBeInstanceOf(WriteNotAppliedError);
  });

  it('a note created answers the note', async () => {
    const client = clientOver(async () => json({ id: 9, content: 'hello', created_at: '2026-01-01T00:00:00Z' }));
    await expect(client.createNote(note)).resolves.toMatchObject({ id: 9 });
  });
});
