// A file is sent to Affinity as one multipart part whose length is declared:
// its bytes are read from the host as a stream, text composed in the program
// body is its UTF-8 bytes, and a file with no length is refused before anything
// is sent.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import type { StreamingFetch, StreamingRequestInit } from 'module-kit/request_body';
import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { AffinityAPIClient } from '../api_client';
import { createFile } from '../note_file';
import { AffinityOperations } from '../operations';

interface Upload {
  url: string;
  headers: Record<string, string>;
  body: string;
}

async function collected(body: StreamingRequestInit['body']): Promise<Uint8Array> {
  const source = typeof body === 'function' ? body() : body;
  if (source === undefined || source === null) return new Uint8Array();
  if (typeof source === 'string') return new TextEncoder().encode(source);
  if (source instanceof Uint8Array) return source;
  const pieces: Uint8Array[] = [];
  for await (const piece of source as AsyncIterable<Uint8Array>) pieces.push(piece);
  return Uint8Array.from(pieces.flatMap((piece) => [...piece]));
}

function setup(read: (name: string) => AsyncIterable<Uint8Array>) {
  const uploads: Upload[] = [];
  const fetch: StreamingFetch = async (input, init) => {
    const body = await collected(init?.body);
    uploads.push({ url: String(input), headers: Object.fromEntries(Object.entries(init?.headers ?? {})), body: new TextDecoder().decode(body) });
    return new Response(JSON.stringify({ id: 1, name: 'f', size: 1, created_at: '2026-01-01T00:00:00Z' }), { status: 200, headers: { 'content-type': 'application/json' } });
  };
  const client = new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch, retry: { sleep: async () => undefined } });
  const host = { files: { read: (ref: { name?: string }) => read(ref.name ?? '') } };
  const write = (file: Record<string, unknown>) => ({
    recordType: 'File',
    fields: { file },
    parentLinks: [{ recordType: 'Organization', externalId: '3', edgeName: 'Files' }],
    mutationContext: {} as never,
  });
  return { operations: new AffinityOperations(client), host, write, uploads };
}

const bytesOf = (text: string) =>
  (async function* () {
    yield new TextEncoder().encode(text);
  })();
const stored = { name: 'a.txt', contentType: 'text/plain', source: { adapterType: 'x', handle: 'h' } };

describe('sending the bytes of a file to Affinity', () => {
  it('a stored file is one POST /entity-files whose part is as long as the file says', async () => {
    const { operations, host, write, uploads } = setup(() => bytesOf('hello world'));
    await createFile({ operations, host, write: write({ ...stored, size: 11 }) });
    expect(uploads).toHaveLength(1);
    const [upload] = uploads;
    expect(upload.url).toBe('https://affinity.test/entity-files');
    expect(upload.body).toContain('name="organization_id"\r\n\r\n3\r\n');
    expect(upload.body).toContain('name="file"; filename="a.txt"\r\nContent-Type: text/plain\r\n\r\nhello world\r\n');
    expect(Number(upload.headers['content-length'])).toBe(new TextEncoder().encode(upload.body).length);
    expect(upload.headers['content-type']).toMatch(/^multipart\/form-data; boundary=/);
  });

  it('a file name is sent as written, not percent-encoded (M3)', async () => {
    const { operations, host, write, uploads } = setup(() => bytesOf('hello world'));
    await createFile({ operations, host, write: write({ ...stored, name: 'résumé v2.pdf', size: 11 }) });
    expect(uploads[0].body).toContain('filename="résumé v2.pdf"');
    expect(Number(uploads[0].headers['content-length'])).toBe(new TextEncoder().encode(uploads[0].body).length);
  });

  it("text composed in the program body is one part as long as its UTF-8 bytes", async () => {
    const { operations, host, write, uploads } = setup(() => {
      throw new Error('not read');
    });
    await createFile({ operations, host, write: write({ name: 'note.txt', content: 'héllo €' }) });
    const [upload] = uploads;
    expect(upload.body).toContain('\r\n\r\nhéllo €\r\n');
    expect(Number(upload.headers['content-length'])).toBe(new TextEncoder().encode(upload.body).length);
  });

  it.each([
    ['a stored file with no size', { ...stored }],
    ['a file that carries only a web address', { name: 'a.txt', url: 'https://files.example/a.txt' }],
  ])('%s is refused before anything is sent', async (_label, file) => {
    const { operations, host, write, uploads } = setup(() => bytesOf('x'));
    const error: unknown = await createFile({ operations, host, write: write(file) }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).toMatchObject({
      message:
        'AffinityAdapter.createFile: the file "a.txt" carries no length, and Affinity takes a file in one request that declares its length. ' +
        'A file made from a web address has no length: pass a file that came from a module or was stored instead.',
    });
    expect(uploads).toHaveLength(0);
  });

  it('the host ending the call reaches the caller', async () => {
    const { operations, host, write } = setup(() => {
      throw new Error('listen-fire stopped this request: the call is over');
    });
    await expect(createFile({ operations, host, write: write({ ...stored, size: 11 }) })).rejects.toThrow('listen-fire stopped this request');
  });
});
