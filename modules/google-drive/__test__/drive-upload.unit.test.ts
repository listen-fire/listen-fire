// A file listen-fire holds is uploaded to Drive in Google's resumable upload:
// one request opens the session with the metadata, and one PUT streams the
// file from the host's file store with its length. The fetch here stands in
// for a component's, which takes a function that opens a source as a body.

import type { ModuleLog } from 'module-kit';
import type { FileRef, WriteInput } from 'movement-engine/public/adapter';

import { refusingKv } from 'module-kit';
import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';
import { GoogleDriveFilesAdapter } from '../drive/adapter';
import { GoogleDriveClient } from '../drive/drive_client';

const quiet: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

interface Sent {
  method: string;
  url: string;
  headers: Record<string, string>;
  body: Uint8Array | null;
}

/** A body as a component's fetch sends it: a function is opened, a source read to its end. */
async function bytesOf(body: unknown): Promise<Uint8Array | null> {
  if (body === undefined || body === null) return null;
  const source: unknown = typeof body === 'function' ? body() : body;
  if (typeof source === 'string') return new TextEncoder().encode(source);
  if (source instanceof Uint8Array) return source;
  if (typeof source === 'object' && source !== null && Symbol.asyncIterator in source) {
    const chunks: Uint8Array[] = [];
    for await (const chunk of source as AsyncIterable<Uint8Array>) chunks.push(chunk);
    return new Uint8Array(Buffer.concat(chunks));
  }
  throw new Error('a body this fetch cannot read');
}

const SESSION = 'https://drive.test/upload/drive/v3/files?uploadType=resumable&upload_id=s-1';

function harness(input: { answers: Array<(sent: Sent) => Response>; chunks?: Uint8Array[]; log?: (line: string) => void; uploadSends?: number }) {
  const sent: Sent[] = [];
  const opened: FileRef[] = [];
  const answers = [...input.answers];
  const fetcher: typeof fetch = async (url, init) => {
    const headers = Object.fromEntries(Object.entries((init?.headers ?? {}) as Record<string, string>).map(([name, value]) => [name.toLowerCase(), value]));
    const request: Sent = { method: init?.method ?? 'GET', url: String(url), headers, body: await bytesOf(init?.body) };
    sent.push(request);
    const answer = answers.shift();
    if (answer === undefined) throw new Error(`no answer scripted for ${request.method} ${request.url}`);
    return answer(request);
  };
  const chunks = input.chunks ?? [];
  const client = new GoogleDriveClient({ accessToken: async () => 'tok', fetch: fetcher, baseUrl: 'https://drive.test', retry: { sleep: async () => {} }, ...(input.uploadSends === undefined ? {} : { uploadSends: input.uploadSends }) });
  const adapter = new GoogleDriveFilesAdapter({
    client: async () => client,
    kv: refusingKv('no grants in these tests'),
    files: {
      read: (ref) => {
        opened.push(ref);
        return (async function* () {
          yield* chunks;
        })();
      },
    },
    readFile: async () => {
      throw new Error('nothing is fetched at a url');
    },
    log: input.log === undefined ? quiet : { ...quiet, info: input.log },
  });
  return { adapter, sent, opened };
}

const write = (file: unknown, name = 'report.pdf'): WriteInput =>
  ({
    recordType: 'File',
    fields: { name, file },
    mutationContext: {} as never,
    parentLinks: [{ recordType: 'Folder', externalId: 'fold-1', edgeName: 'Files' }],
  }) as WriteInput;

const stored = (size?: number): Record<string, unknown> => ({
  __brand: 'FileRef',
  name: 'report.pdf',
  contentType: 'application/pdf',
  ...(size !== undefined ? { size } : {}),
  source: { ownerAdapterType: 'document-store', handle: 'doc-1' },
});

const opensSession = (): Response => new Response(null, { status: 200, headers: { Location: SESSION } });
const madeFile = (): Response => Response.json({ id: 'up-1', webViewLink: 'https://drive.google.com/file/d/up-1' });

describe('an upload of a file listen-fire holds', () => {
  it('opens a session with the metadata, then streams the whole file from the store with its length', async () => {
    const chunks = [new Uint8Array([1, 2, 3]), new Uint8Array([4, 5]), new Uint8Array([6])];
    const { adapter, sent, opened } = harness({ answers: [opensSession, madeFile], chunks });
    const result = await adapter.createRecord(write(stored(6)));
    expect(result.externalId).toBe('up-1');
    expect(sent.map((r) => `${r.method} ${r.url}`)).toEqual(['POST https://drive.test/upload/drive/v3/files?fields=id%2CwebViewLink%2Csize&uploadType=resumable', `PUT ${SESSION}`]);
    const [open, put] = sent;
    expect(open.headers).toMatchObject({ 'content-type': 'application/json; charset=UTF-8', 'x-upload-content-type': 'application/pdf', 'x-upload-content-length': '6', authorization: 'Bearer tok' });
    expect(JSON.parse(new TextDecoder().decode(open.body ?? new Uint8Array()))).toEqual({ name: 'report.pdf', parents: ['fold-1'] });
    expect(put.headers).toMatchObject({ 'content-type': 'application/pdf', 'content-length': '6', authorization: 'Bearer tok' });
    expect(put.body).toEqual(new Uint8Array([1, 2, 3, 4, 5, 6]));
    expect(opened).toHaveLength(1);
  });

  it('sends the whole file again from the start when Google asks it to slow down, opening the store anew', async () => {
    const chunks = [new Uint8Array([7, 8]), new Uint8Array([9])];
    const slowDown = (): Response => Response.json({ error: { code: 429, message: 'Rate limit exceeded' } }, { status: 429 });
    const { adapter, sent, opened } = harness({ answers: [opensSession, slowDown, madeFile], chunks });
    await adapter.createRecord(write(stored(3)));
    expect(sent.map((r) => r.method)).toEqual(['POST', 'PUT', 'PUT']);
    expect(sent[1].body).toEqual(new Uint8Array([7, 8, 9]));
    expect(sent[2].body).toEqual(new Uint8Array([7, 8, 9]));
    expect(opened).toHaveLength(2);
  });

  it('is refused by name as not applied when the file value carries no length, and nothing is sent', async () => {
    const { adapter, sent, opened } = harness({ answers: [] });
    const upload = adapter.createRecord(write(stored()));
    await expect(upload).rejects.toThrow("Google Drive cannot upload 'report.pdf': the file value carries no length, and the upload declares the file's length before it sends it. Nothing was sent.");
    await expect(upload).rejects.toBeInstanceOf(WriteNotAppliedError);
    expect([sent, opened]).toEqual([[], []]);
  });

  it("fails with Google's words when Google will not open the session", async () => {
    const full = (): Response => Response.json({ error: { code: 403, message: 'The user has exceeded their Drive storage quota', errors: [{ reason: 'storageQuotaExceeded' }] } }, { status: 403 });
    const { adapter, sent } = harness({ answers: [full] });
    await expect(adapter.createRecord(write(stored(6)))).rejects.toThrow(
      "Google Drive: uploading 'report.pdf' failed: Google answered HTTP 403, storageQuotaExceeded: The user has exceeded their Drive storage quota",
    );
    expect(sent).toHaveLength(1);
  });

  it('fails by name when Google opens no session, and sends no bytes', async () => {
    const { adapter, sent, opened } = harness({ answers: [() => new Response(null, { status: 200 })] });
    await expect(adapter.createRecord(write(stored(6)))).rejects.toThrow(
      "Google Drive: uploading 'report.pdf' failed: Google opened no upload session (its answer named no Location). Nothing was sent.",
    );
    expect([sent.length, opened.length]).toEqual([1, 0]);
  });

  it("fails with Google's words when the session has gone (Google answers 404)", async () => {
    const gone = (): Response => Response.json({ error: { code: 404, message: 'Not Found', errors: [{ reason: 'notFound' }] } }, { status: 404 });
    const { adapter } = harness({ answers: [opensSession, gone], chunks: [new Uint8Array(6)] });
    await expect(adapter.createRecord(write(stored(6)))).rejects.toThrow("Google Drive: uploading 'report.pdf' failed: Google answered HTTP 404, notFound: Not Found");
  });

  it('sends inline text given as the File in the same upload', async () => {
    const { adapter, sent, opened } = harness({ answers: [opensSession, madeFile] });
    await adapter.createRecord(write('hello world', 'notes.txt'));
    expect(sent[0].headers).toMatchObject({ 'x-upload-content-type': 'text/plain', 'x-upload-content-length': '11' });
    expect(new TextDecoder().decode(sent[1].body ?? new Uint8Array())).toBe('hello world');
    expect(opened).toEqual([]);
  });
});

// After a PUT that may have reached Google (cut off, timed out, a 5xx), the
// module asks the same session for its state, as Google's resumable upload
// documents it: an empty PUT with `Content-Range: bytes */<total>`. Google
// answers the finished file (200 or 201) or `308` with the bytes it holds.
describe('an upload interrupted after it may have reached Google', () => {
  const cut = (): Response => {
    throw new TypeError('fetch failed: the connection was reset');
  };
  const busy = (): Response => Response.json({ error: { code: 503, message: 'Backend Error' } }, { status: 503 });
  const holds = (range?: string) => (): Response => new Response(null, { status: 308, ...(range !== undefined ? { headers: { Range: range } } : {}) });
  const gone = (): Response => Response.json({ error: { code: 404, message: 'Not Found', errors: [{ reason: 'notFound' }] } }, { status: 404 });
  const chunks = [new Uint8Array([1, 2, 3]), new Uint8Array([4, 5]), new Uint8Array([6])];
  const askedStatus = (request: Sent) =>
    request.method === 'PUT' && request.url === SESSION && request.headers['content-range'] === 'bytes */6' && request.headers['content-length'] === '0' && (request.body?.byteLength ?? 0) === 0;

  it('asks the same session after a PUT is cut off, and returns the file Google says it finished', async () => {
    const { adapter, sent } = harness({ answers: [opensSession, cut, madeFile], chunks });
    const result = await adapter.createRecord(write(stored(6)));
    expect(result.externalId).toBe('up-1');
    expect(sent.map((r) => `${r.method} ${r.url}`)).toEqual(['POST https://drive.test/upload/drive/v3/files?fields=id%2CwebViewLink%2Csize&uploadType=resumable', `PUT ${SESSION}`, `PUT ${SESSION}`]);
    expect(askedStatus(sent[2])).toBe(true);
  });

  it('asks the same session after Google answers the PUT with a server error, and returns the file it finished', async () => {
    const { adapter, sent } = harness({ answers: [opensSession, busy, madeFile], chunks });
    expect((await adapter.createRecord(write(stored(6)))).externalId).toBe('up-1');
    expect(askedStatus(sent[2])).toBe(true);
  });

  it('asks the same session after Google answers the PUT 408, as after a timeout, and returns the file it finished', async () => {
    const timedOut = (): Response => Response.json({ error: { code: 408, message: 'Request Timeout' } }, { status: 408 });
    const { adapter, sent } = harness({ answers: [opensSession, timedOut, madeFile], chunks });
    expect((await adapter.createRecord(write(stored(6)))).externalId).toBe('up-1');
    expect(askedStatus(sent[2])).toBe(true);
  });

  it('sends the rest of the file to the same session from the byte Google names, and returns the file', async () => {
    const { adapter, sent, opened } = harness({ answers: [opensSession, cut, holds('bytes=0-3'), madeFile], chunks });
    expect((await adapter.createRecord(write(stored(6)))).externalId).toBe('up-1');
    expect(sent.map((r) => r.method)).toEqual(['POST', 'PUT', 'PUT', 'PUT']);
    const resumed = sent[3];
    expect(resumed.url).toBe(SESSION);
    expect(resumed.headers).toMatchObject({ 'content-range': 'bytes 4-5/6', 'content-length': '2', 'content-type': 'application/pdf' });
    expect(resumed.body).toEqual(new Uint8Array([5, 6]));
    expect(opened).toHaveLength(2);
  });

  it('sends the whole file again to the same session when Google holds none of it', async () => {
    const { adapter, sent } = harness({ answers: [opensSession, cut, holds(), madeFile], chunks });
    expect((await adapter.createRecord(write(stored(6)))).externalId).toBe('up-1');
    expect(sent[3].headers).toMatchObject({ 'content-range': 'bytes 0-5/6', 'content-length': '6' });
    expect(sent[3].body).toEqual(new Uint8Array([1, 2, 3, 4, 5, 6]));
  });

  it('may have made the file, by name, when the status request fails too after its retries; no second session and no more bytes', async () => {
    const { adapter, sent } = harness({ answers: [opensSession, cut, busy, busy, busy, busy], chunks });
    const upload = adapter.createRecord(write(stored(6)));
    await expect(upload).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(upload).rejects.toThrow(/^Google Drive: uploading 'report\.pdf' may have made the file: .*Look in the folder before running again\.$/);
    expect(sent.map((r) => r.method)).toEqual(['POST', 'PUT', 'PUT', 'PUT', 'PUT', 'PUT']);
    expect(sent.slice(2).every(askedStatus)).toBe(true);
  });

  it('is not worded as a token refused when the status question meets a 401: the cut PUT may have made the file', async () => {
    const refused = (): Response => Response.json({ error: { code: 401, message: 'Request had invalid authentication credentials.' } }, { status: 401 });
    const { adapter, sent } = harness({ answers: [opensSession, cut, refused], chunks });
    const upload = adapter.createRecord(write(stored(6)));
    await expect(upload).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(upload).rejects.not.toBeInstanceOf(CredentialRefusedError);
    await expect(upload).rejects.toThrow(/^Google Drive: uploading 'report\.pdf' may have made the file: .+\. Look in the folder before running again\.$/);
    expect(sent.map((r) => r.method)).toEqual(['POST', 'PUT', 'PUT']);
    expect(askedStatus(sent[2])).toBe(true);
  });

  it('may have made the file when Google says the session is gone', async () => {
    const { adapter } = harness({ answers: [opensSession, cut, gone], chunks });
    const upload = adapter.createRecord(write(stored(6)));
    await expect(upload).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(upload).rejects.toThrow(/the upload session is gone/);
  });

  // The cut PUT may still finish on Google's side after the status answer, so
  // whatever the resumed PUT meets, the file may exist.
  it.each([
    ['answered 401', (): Response => Response.json({ error: { code: 401, message: 'Request had invalid authentication credentials.' } }, { status: 401 })],
    ['answered 403', (): Response => Response.json({ error: { code: 403, message: 'Forbidden', errors: [{ reason: 'forbidden' }] } }, { status: 403 })],
    ['answered 404', gone],
    [
      'refused by the host',
      (): Response => {
        throw new Error('listen-fire refused this request: the call is past its deadline');
      },
    ],
  ])('may have made the file when the resumed PUT is %s after a cut one', async (_what, resumed) => {
    const { adapter, sent } = harness({ answers: [opensSession, cut, holds('bytes=0-3'), resumed], chunks });
    const upload = adapter.createRecord(write(stored(6)));
    await expect(upload).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(upload).rejects.toThrow(/^Google Drive: uploading 'report\.pdf' may have made the file: .+\. Look in the folder before running again\.$/);
    expect(sent).toHaveLength(4);
  });

  it('stops after 20 sends, as may have made the file, when each moves Google on by a byte', async () => {
    const long = [new Uint8Array(40)];
    const rounds = Array.from({ length: 20 }, (_, round) => [cut, holds(`bytes=0-${round}`)]).flat();
    const { adapter, sent } = harness({ answers: [opensSession, ...rounds, madeFile], chunks: long });
    const upload = adapter.createRecord(write(stored(40)));
    await expect(upload).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(upload).rejects.toThrow(/Google holds 20 of its 40 bytes after 20 sends/);
    expect(sent).toHaveLength(41);
  });

  it('stops after the sends the upload_sends setting allows', async () => {
    const long = [new Uint8Array(40)];
    const rounds = Array.from({ length: 3 }, (_, round) => [cut, holds(`bytes=0-${round}`)]).flat();
    const { adapter, sent } = harness({ answers: [opensSession, ...rounds], chunks: long, uploadSends: 3 });
    await expect(adapter.createRecord(write(stored(40)))).rejects.toThrow(/Google holds 3 of its 40 bytes after 3 sends/);
    expect(sent).toHaveLength(7);
  });

  it('stops, as may have made the file, when a resumed PUT moves Google no further', async () => {
    const { adapter, sent } = harness({ answers: [opensSession, cut, holds('bytes=0-3'), cut, holds('bytes=0-3')], chunks });
    await expect(adapter.createRecord(write(stored(6)))).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(sent).toHaveLength(5);
  });
});

// A 2xx answer to the upload is Google saying it made the file, even when
// the answer cannot be read: the session is asked for the file's record.
describe('an upload Google accepted with an answer that cannot be read', () => {
  const chunks = [new Uint8Array([1, 2, 3, 4, 5, 6])];
  const busy = (): Response => Response.json({ error: { code: 503, message: 'Backend Error' } }, { status: 503 });

  it.each([
    ['not JSON', () => new Response('ok', { status: 200 })],
    ['no id', () => Response.json({})],
  ])('(%s) asks the session for the file, and returns it', async (_what, accepted) => {
    const { adapter, sent } = harness({ answers: [opensSession, accepted, madeFile], chunks });
    expect((await adapter.createRecord(write(stored(6)))).externalId).toBe('up-1');
    expect(sent[2].headers['content-range']).toBe('bytes */6');
  });

  it('may have made the file, by name, when the session cannot be asked either', async () => {
    const { adapter } = harness({ answers: [opensSession, () => new Response('ok', { status: 200 }), busy, busy, busy, busy], chunks });
    const upload = adapter.createRecord(write(stored(6)));
    await expect(upload).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(upload).rejects.toThrow(/^Google Drive: uploading 'report\.pdf' may have made the file: Google accepted the upload, but its answer could not be read/);
  });
});

describe('where an upload goes, and what goes in its headers', () => {
  const chunks = [new Uint8Array([1, 2, 3, 4, 5, 6])];
  const opensAt = (location: string) => (): Response => new Response(null, { status: 200, headers: { Location: location } });

  it('sends the open request and every PUT only to the root it was given, and the status request to the same session', async () => {
    const cut = (): Response => {
      throw new TypeError('fetch failed');
    };
    const { adapter, sent } = harness({ answers: [opensSession, cut, madeFile], chunks });
    await adapter.createRecord(write(stored(6)));
    expect(sent.every((r) => r.url.startsWith('https://drive.test/upload/drive/v3/files?'))).toBe(true);
    expect(sent.slice(1).every((r) => r.url === SESSION)).toBe(true);
  });

  it('takes a session named by a path on the same host', async () => {
    const { adapter, sent } = harness({ answers: [opensAt('/upload/drive/v3/files?uploadType=resumable&upload_id=s-2'), madeFile], chunks });
    await adapter.createRecord(write(stored(6)));
    expect(sent[1].url).toBe('https://drive.test/upload/drive/v3/files?uploadType=resumable&upload_id=s-2');
  });

  it('refuses a session on another host by name, as not applied, and sends it nothing', async () => {
    const { adapter, sent, opened } = harness({ answers: [opensAt('https://elsewhere.example/up?upload_id=1')], chunks });
    const upload = adapter.createRecord(write(stored(6)));
    await expect(upload).rejects.toBeInstanceOf(WriteNotAppliedError);
    await expect(upload).rejects.toThrow("Google Drive: uploading 'report.pdf' failed: Google named its upload session on elsewhere.example, not drive.test. Nothing was sent.");
    expect([sent.length, opened.length]).toEqual([1, 0]);
  });

  it('refuses a session address that is not one, by name, as not applied', async () => {
    const { adapter, sent } = harness({ answers: [opensAt('http://[')], chunks });
    const upload = adapter.createRecord(write(stored(6)));
    await expect(upload).rejects.toBeInstanceOf(WriteNotAppliedError);
    await expect(upload).rejects.toThrow("Google Drive: uploading 'report.pdf' failed: Google named its upload session at an address that cannot be read. Nothing was sent.");
    expect(sent).toHaveLength(1);
  });

  it('puts no session address in the text of a failure', async () => {
    const cut = (): Response => {
      throw new TypeError('fetch failed');
    };
    const gone = (): Response => Response.json({ error: { code: 404, message: 'Not Found', errors: [{ reason: 'notFound' }] } }, { status: 404 });
    const { adapter } = harness({ answers: [opensSession, cut, gone], chunks });
    const failure: unknown = await adapter.createRecord(write(stored(6))).catch((err: unknown) => err);
    expect(String(failure)).toMatch(/the upload session is gone/);
    expect(String(failure)).not.toContain('upload_id');
  });

  it('uploads a file of no bytes with a length of 0', async () => {
    const { adapter, sent } = harness({ answers: [opensSession, madeFile], chunks: [] });
    expect((await adapter.createRecord(write(stored(0)))).externalId).toBe('up-1');
    expect(sent[0].headers['x-upload-content-length']).toBe('0');
    expect(sent[1].headers['content-length']).toBe('0');
    expect(sent[1].body?.byteLength ?? 0).toBe(0);
  });

  it.each([
    ['a slash', 'Q3/Q4 report.pdf'],
    ['a quote', `Acme's "final" report.pdf`],
    ['a line break', 'report\r\nX-Injected: yes.pdf'],
    ['1,000 characters', 'r'.repeat(996) + '.pdf'],
  ])('sends a name holding %s only inside the JSON metadata, never in a header', async (_what, name) => {
    const { adapter, sent } = harness({ answers: [opensSession, madeFile], chunks });
    await adapter.createRecord(write(stored(6), name));
    expect(JSON.parse(new TextDecoder().decode(sent[0].body ?? new Uint8Array())).name).toBe(name);
    for (const request of sent) expect(Object.values(request.headers).some((value) => value.includes(name))).toBe(false);
  });

  it.each([
    ['a slash', 'Q3/Q4 brief'],
    ['a quote', `Acme's "final" brief`],
    ['a line break', 'brief\r\ncontent-type: text/html'],
    ['1,000 characters', 'b'.repeat(1000)],
  ])('writes a Doc whose name holds %s only inside the JSON part, under fixed part headers', async (_what, name) => {
    const { adapter, sent } = harness({ answers: [madeFile] });
    const doc = write(undefined, name);
    doc.fields = { name, content: 'Dear Acme' };
    await adapter.createRecord(doc);
    const body = new TextDecoder().decode(sent[0].body ?? new Uint8Array());
    const boundary = /boundary=(.+)$/.exec(sent[0].headers['content-type'] ?? '')?.[1] ?? '';
    const parts = body.split(`--${boundary}`).slice(1, -1);
    expect(parts.map((part) => part.slice(0, part.indexOf('\r\n\r\n')))).toEqual(['\r\ncontent-type: application/json', '\r\ncontent-type: text/plain']);
    expect(JSON.parse(parts[0]!.slice(parts[0]!.indexOf('\r\n\r\n') + 4, -2)).name).toBe(name);
  });

  it('sends a content type with parameters as it is', async () => {
    const { adapter, sent } = harness({ answers: [opensSession, madeFile], chunks });
    await adapter.createRecord(write({ ...stored(6), contentType: 'text/csv; charset="utf-8"' }));
    expect([sent[0].headers['x-upload-content-type'], sent[1].headers['content-type']]).toEqual(['text/csv; charset="utf-8"', 'text/csv; charset="utf-8"']);
  });

  it('refuses a content type holding a control character by name, as not applied, and sends nothing', async () => {
    const { adapter, sent } = harness({ answers: [], chunks });
    const upload = adapter.createRecord(write({ ...stored(6), contentType: 'text/plain\r\nX-A: b' }));
    await expect(upload).rejects.toBeInstanceOf(WriteNotAppliedError);
    await expect(upload).rejects.toThrow("Google Drive cannot upload 'report.pdf': its content type holds a control character, and the type is sent in a header. Nothing was sent.");
    expect(sent).toEqual([]);
  });

  it('shows a control character in a name as ? in its texts', async () => {
    const { adapter } = harness({ answers: [opensAt('https://elsewhere.example/up')], chunks });
    await expect(adapter.createRecord(write(stored(6), 'a\r\nb.pdf'))).rejects.toThrow("Google Drive: uploading 'a??b.pdf' failed:");
  });
});

describe('what an upload that fails is reported as', () => {
  const chunks = [new Uint8Array([1, 2, 3, 4, 5, 6])];
  const busy = (): Response => Response.json({ error: { code: 503, message: 'Backend Error' } }, { status: 503 });
  const cut = (): Response => {
    throw new TypeError('fetch failed');
  };

  it('sends the open request again after a server error, since a session alone makes no file', async () => {
    const { adapter, sent } = harness({ answers: [busy, opensSession, madeFile], chunks });
    expect((await adapter.createRecord(write(stored(6)))).externalId).toBe('up-1');
    expect(sent.map((r) => r.method)).toEqual(['POST', 'POST', 'PUT']);
  });

  it.each([
    ['server errors', busy],
    ['a connection cut off', cut],
  ])('is not applied when every try of the open request meets %s', async (_what, failing) => {
    const { adapter, opened } = harness({ answers: [failing, failing, failing, failing], chunks });
    const upload = adapter.createRecord(write(stored(6)));
    await expect(upload).rejects.toBeInstanceOf(WriteNotAppliedError);
    await expect(upload).rejects.toThrow(/^Google Drive: uploading 'report\.pdf' failed: no upload session was opened \(.*\)\. Nothing was sent\.$/);
    expect(opened).toEqual([]);
  });

  it('passes on a token Google refuses on the first PUT (401), for the host to sign in again, and sends it once', async () => {
    const refused = (): Response => Response.json({ error: { code: 401, message: 'Request had invalid authentication credentials.' } }, { status: 401 });
    const { adapter, sent } = harness({ answers: [opensSession, refused], chunks });
    await expect(adapter.createRecord(write(stored(6)))).rejects.toBeInstanceOf(CredentialRefusedError);
    expect(sent.map((r) => r.method)).toEqual(['POST', 'PUT']);
  });

  it.each([
    ['the open request', [(): Response => Response.json({ error: { code: 403, message: 'quota', errors: [{ reason: 'storageQuotaExceeded' }] } }, { status: 403 })]],
    ['the PUT', [opensSession, (): Response => Response.json({ error: { code: 400, message: 'Bad Request', errors: [{ reason: 'badContent' }] } }, { status: 400 })]],
  ])("is not applied when Google refuses %s with a 4xx", async (_what, answers) => {
    const { adapter } = harness({ answers, chunks });
    await expect(adapter.createRecord(write(stored(6)))).rejects.toMatchObject({ writeOutcome: 'not_applied' });
  });

  it('may have made the file when Google holds another length than was sent, naming both', async () => {
    const short = (): Response => Response.json({ id: 'up-1', webViewLink: 'https://drive.google.com/file/d/up-1', size: '5' });
    const { adapter } = harness({ answers: [opensSession, short], chunks });
    const upload = adapter.createRecord(write(stored(6)));
    await expect(upload).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(upload).rejects.toThrow("Google Drive: uploading 'report.pdf' made the file up-1, but Google holds 5 bytes of it, not the 6 sent. Look in the folder before running again.");
  });

  it('logs a name as JSON, so a line break in it starts no line', async () => {
    const lines: string[] = [];
    const { adapter } = harness({ answers: [opensSession, madeFile], chunks, log: (line) => lines.push(line) });
    await adapter.createRecord(write(stored(6), 'a\nforged line'));
    expect(lines).toEqual(['[GDrive] Uploaded "a\\nforged line" → up-1']);
  });
});
