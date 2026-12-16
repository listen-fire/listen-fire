// A file's bytes move through the host as a stream: an upload is one multipart part of known length, opened again for
// each attempt (the kit's retries and the name conflict retry), and a download follows Attio's redirect to a signed link
// with a second request that carries no Authorization, then hands the body on without collecting it. Each test runs the
// module over an Attio stand-in and a signed link host on loopback.

import { createHash } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';
import { createServer, type IncomingHttpHeaders, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { join } from 'node:path';

import type { FileRef } from 'engine-contracts';
import { loadedModule, moduleManifest, refusingKv } from 'module-kit';
import type { FileBytes, ModuleFileStreams } from 'module-kit/define';
import { lentContext } from 'module-kit/in_process';
import type { StreamingRequestInit } from 'module-kit/request_body';

import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { attioFileTooLarge } from '../api_client';
import { AttioAPIClient, attioModule } from '../index';
import packageJson from '../package.json';

jest.setTimeout(60_000);

const FIVE_MIB = 5 * 1024 * 1024;
const CHUNK = 65_536;
const TOKEN = 'tok-secret-4f1c';
const SIGNATURE = 'sig-secret-9b7e';

/** Byte i of the test file: a repeating pattern that no shorter or reordered copy matches. */
function* pattern(total: number): Generator<Uint8Array> {
  for (let at = 0; at < total; at += CHUNK) {
    yield Uint8Array.from({ length: Math.min(CHUNK, total - at) }, (_, i) => ((at + i) * 7 + Math.floor((at + i) / 251)) % 256);
  }
}

function sha256Of(chunks: Iterable<Uint8Array>): string {
  const hash = createHash('sha256');
  for (const chunk of chunks) hash.update(chunk);
  return hash.digest('hex');
}

const EXPECTED = sha256Of(pattern(FIVE_MIB));

async function* asyncOf(chunks: Iterable<Uint8Array>): AsyncGenerator<Uint8Array> {
  for (const chunk of chunks) yield chunk;
}

interface Upload {
  fileName: string;
  contentLength: string | undefined;
  /** The SHA-256 of the file part's bytes alone. */
  partSha256: string;
  partLength: number;
}

interface Stand {
  attio: string;
  uploads: Upload[];
  /** Headers of each request Attio's own host answered, and of each the signed link host answered. */
  attioRequests: { url: string; headers: IncomingHttpHeaders }[];
  signedRequests: { url: string; headers: IncomingHttpHeaders }[];
  takenNames: Set<string>;
  slowDownOnce: boolean;
  /** Answer a download with this status on Attio's own host. */
  downloadStatus: number | undefined;
  /** Where the signed link answers: its status, or a cut after this many bytes of the 5 MiB it states. */
  signedStatus: number;
  cutSignedAt: number | undefined;
  /** The signed link answers with another redirect. */
  signedRedirects: boolean;
  /** Where Attio's download answer sends the caller, in place of the signed link. */
  location: string | undefined;
  stop(): Promise<void>;
}

async function listening(handler: (request: IncomingMessage, response: ServerResponse) => void | Promise<void>): Promise<{ server: Server; base: string }> {
  const server = createServer((request, response) => void handler(request, response));
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the stand-in did not listen on a port');
  return { server, base: `http://127.0.0.1:${address.port}` };
}

async function stand(): Promise<Stand> {
  const state: Stand = {
    attio: '',
    uploads: [],
    attioRequests: [],
    signedRequests: [],
    takenNames: new Set(),
    slowDownOnce: false,
    downloadStatus: undefined,
    signedStatus: 200,
    cutSignedAt: undefined,
    signedRedirects: false,
    location: undefined,
    stop: async () => undefined,
  };
  const signed = await listening(async (request, response) => {
    state.signedRequests.push({ url: request.url ?? '', headers: request.headers });
    request.resume();
    if (state.signedRedirects) {
      response.writeHead(302, { location: '/elsewhere' }).end();
      return;
    }
    if (state.signedStatus !== 200) {
      response.writeHead(state.signedStatus, { 'content-type': 'text/plain' }).end('the signed link has gone');
      return;
    }
    response.writeHead(200, { 'content-type': 'application/pdf', 'content-length': String(FIVE_MIB) });
    let sent = 0;
    for (const chunk of pattern(FIVE_MIB)) {
      if (state.cutSignedAt !== undefined && sent >= state.cutSignedAt) {
        response.destroy();
        return;
      }
      sent += chunk.length;
      if (!response.write(chunk)) await new Promise((drained) => response.once('drain', drained));
    }
    response.end();
  });
  const attio = await listening(async (request, response) => {
    const url = request.url ?? '';
    state.attioRequests.push({ url, headers: request.headers });
    if (url === '/v2/files/upload') {
      const parts: Buffer[] = [];
      for await (const chunk of request) parts.push(Buffer.from(chunk));
      const body = Buffer.concat(parts);
      const boundary = /boundary=(.+)$/.exec(String(request.headers['content-type']))?.[1] ?? '';
      const head = body.indexOf('filename="');
      const fileName = body.subarray(head + 10, body.indexOf('"', head + 10)).toString();
      const start = body.indexOf('\r\n\r\n', head) + 4;
      const end = body.indexOf(`\r\n--${boundary}`, start);
      const part = body.subarray(start, end);
      state.uploads.push({ fileName, contentLength: request.headers['content-length'], partSha256: createHash('sha256').update(part).digest('hex'), partLength: part.length });
      if (state.slowDownOnce) {
        state.slowDownOnce = false;
        response.writeHead(429).end('slow down');
        return;
      }
      if (state.takenNames.has(fileName)) {
        response
          .writeHead(409, { 'content-type': 'application/json' })
          .end(JSON.stringify({ status_code: 409, type: 'invalid_request_error', code: 'uniqueness_conflict', message: `There is already a file with name "${fileName}".` }));
        return;
      }
      state.takenNames.add(fileName);
      response
        .writeHead(200, { 'content-type': 'application/json' })
        .end(JSON.stringify({ data: { id: { workspace_id: 'w', file_id: `f-${state.uploads.length}` }, name: fileName, content_type: 'application/octet-stream', content_size: part.length } }));
      return;
    }
    if (url.startsWith('/v2/files?')) {
      response
        .writeHead(200, { 'content-type': 'application/json' })
        .end(JSON.stringify({ data: [...state.takenNames].map((name, at) => ({ file_type: 'file', id: { workspace_id: 'w', file_id: `old-${at}` }, name, content_type: null })), pagination: { next_cursor: null } }));
      return;
    }
    if (url === '/v2/files/f-1/download') {
      request.resume();
      if (state.downloadStatus !== undefined) {
        response.writeHead(state.downloadStatus, { 'content-type': 'application/json' }).end(JSON.stringify({ message: `no such file for ${String(request.headers.authorization)}` }));
        return;
      }
      response.writeHead(302, { location: state.location ?? `${signed.base}/blob/f-1?X-Signature=${SIGNATURE}` }).end();
      return;
    }
    response.writeHead(404).end();
  });
  state.attio = attio.base;
  state.stop = () =>
    Promise.all([attio.server, signed.server].map((server) => new Promise<void>((closed) => (server.closeAllConnections(), server.close(() => closed()))))).then(() => undefined);
  return state;
}

function isSource(body: unknown): body is AsyncIterable<Uint8Array> {
  return typeof body === 'object' && body !== null && Symbol.asyncIterator in body;
}

function webStreamOf(source: AsyncIterable<Uint8Array>): ReadableStream<Uint8Array> {
  const chunks = source[Symbol.asyncIterator]();
  return new ReadableStream<Uint8Array>({
    async pull(controller) {
      const next = await chunks.next();
      if (next.done === true) controller.close();
      else controller.enqueue(next.value);
    },
  });
}

/** The platform's fetch, taking a source, or a function that opens one, as a request body the way a component's fetch does. */
function streamingFetch(seen: StreamingRequestInit[]): (input: Parameters<typeof fetch>[0], init?: StreamingRequestInit) => Promise<Response> {
  return async (input, init) => {
    seen.push(init ?? {});
    const { body, ...rest } = init ?? {};
    const opened = typeof body === 'function' ? body() : body;
    if (!isSource(opened)) return fetch(input, { ...rest, ...(opened instanceof Uint8Array || typeof opened === 'string' ? { body: opened } : {}) });
    return fetch(input, Object.assign({}, rest, { body: webStreamOf(opened), duplex: 'half' }));
  };
}

const quiet = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const noWaiting = { sleep: async () => undefined, random: () => 0 };

function clientOver(base: string, seen: StreamingRequestInit[] = []): AttioAPIClient {
  return new AttioAPIClient({ accessToken: TOKEN, baseUrl: base }, { fetch: streamingFetch(seen), retry: noWaiting });
}

const stored: ModuleFileStreams = {
  put: async (): Promise<FileRef> => ({ __brand: 'FileRef' }),
  read: async function* () {},
};

function moduleOver(base: string, seen: StreamingRequestInit[] = []) {
  return attioModule.create(
    lentContext({
      tenant: 'team-1',
      credential: { name: 'attio_token', fields: async () => ({ accessToken: TOKEN }), update: async () => {} },
      fetch: streamingFetch(seen),
      log: quiet,
      files: stored,
      kv: refusingKv('no kv'),
      baseUrlOverride: base,
      validateResults: false,
    }),
  );
}

let vendor: Stand;
beforeEach(async () => {
  vendor = await stand();
});
afterEach(async () => vendor.stop());

describe('an upload', () => {
  it('after a name conflict opens the file again and sends all of it under the next name, with the full length each time', async () => {
    vendor.takenNames.add('big.bin');
    let opened = 0;
    const source = (): FileBytes => {
      opened += 1;
      return (async function* () {
        yield* pattern(FIVE_MIB);
      })();
    };

    const result = await clientOver(vendor.attio).uploadFile({ file: { source, length: FIVE_MIB, contentType: 'application/octet-stream' }, fileName: 'big.bin', objectSlug: 'people', recordId: 'r-1' });

    expect(result.name).toBe('big (1).bin');
    expect(opened).toBe(2);
    expect(vendor.uploads.map((upload) => [upload.fileName, upload.partLength, upload.partSha256])).toEqual([
      ['big.bin', FIVE_MIB, EXPECTED],
      ['big (1).bin', FIVE_MIB, EXPECTED],
    ]);
    const lengths = vendor.uploads.map((upload) => Number(upload.contentLength));
    expect(lengths[0]).toBeGreaterThan(FIVE_MIB);
    // The two forms differ only by the longer name, which the second form's length counts.
    expect(lengths[1] - lengths[0]).toBe('big (1).bin'.length - 'big.bin'.length);
  });

  it('after a 429 opens the file again and sends all of it', async () => {
    vendor.slowDownOnce = true;
    let opened = 0;
    const source = (): FileBytes => {
      opened += 1;
      return asyncOf(pattern(1024 * 1024));
    };

    const result = await clientOver(vendor.attio).uploadFile({ file: { source, length: 1024 * 1024, contentType: 'application/octet-stream' }, fileName: 'slow.bin', objectSlug: 'people', recordId: 'r-1' });

    expect(result.name).toBe('slow.bin');
    expect(opened).toBe(2);
    expect(vendor.uploads.map((upload) => [upload.fileName, upload.partLength])).toEqual([
      ['slow.bin', 1024 * 1024],
      ['slow.bin', 1024 * 1024],
    ]);
  });

  it('a file over 50 MB is refused as not applied before any request, naming the limit', async () => {
    let opened = 0;
    const length = 50 * 1024 * 1024 + 1;
    const error = await clientOver(vendor.attio)
      .uploadFile({ file: { source: () => ((opened += 1), asyncOf([])), length, contentType: 'application/pdf' }, fileName: 'huge.pdf', objectSlug: 'people', recordId: 'r-1' })
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).toHaveProperty('message', expect.stringContaining('50 MB'));
    expect(opened).toBe(0);
    expect(vendor.attioRequests).toHaveLength(0);
  });

  it('a file of exactly 50 MB is not refused for its size', () => {
    expect(attioFileTooLarge({ fileName: 'edge.pdf', length: 50 * 1024 * 1024 })).toBeUndefined();
  });

  it('hands fetch a function that opens the file, with the form declaring its length', async () => {
    const seen: StreamingRequestInit[] = [];
    await clientOver(vendor.attio, seen).uploadFile({
      file: { source: () => asyncOf(pattern(1024)), length: 1024, contentType: 'text/plain' },
      fileName: 'small.txt',
      objectSlug: 'people',
      recordId: 'r-1',
    });

    const upload = seen.find((init) => init.method === 'POST');
    expect(typeof upload?.body).toBe('function');
    expect(JSON.stringify(upload?.headers)).toContain('content-length');
  });

  it('a body that can be read once is refused by the kit, after the first send and not sent again', async () => {
    vendor.slowDownOnce = true;
    const once = (async function* () {
      yield* pattern(1024 * 1024);
    })();

    await expect(
      clientOver(vendor.attio).uploadFile({ file: { source: once, length: 1024 * 1024, contentType: 'application/octet-stream' }, fileName: 'once.bin', objectSlug: 'people', recordId: 'r-1' }),
    ).rejects.toThrow('HTTP 429 (the request body can be read only once, so it could not be sent again)');
    expect(vendor.uploads).toHaveLength(1);
  });

  it('a file that ends short of its stated length fails the send and is never taken as a file', async () => {
    await expect(
      clientOver(vendor.attio).uploadFile({ file: { source: () => asyncOf(pattern(1000)), length: 2000, contentType: 'text/plain' }, fileName: 'short.txt', objectSlug: 'people', recordId: 'r-1' }),
    ).rejects.toThrow();
    expect(vendor.takenNames.has('short.txt')).toBe(false);
  });
});

describe('a download', () => {
  const ref: FileRef = { __brand: 'FileRef', name: 'report.pdf', source: { adapterType: 'attio', handle: 'f-1' } };

  async function bytesOf(source: AsyncIterable<Uint8Array>): Promise<string> {
    const hash = createHash('sha256');
    for await (const chunk of source) hash.update(chunk);
    return hash.digest('hex');
  }

  it('follows the redirect with a second request that carries no Authorization, and answers the signed link body with its length', async () => {
    const seen: StreamingRequestInit[] = [];
    const answer = await moduleOver(vendor.attio, seen).resolveFileRef?.({ ref });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');

    expect(answer.size).toBe(FIVE_MIB);
    expect(answer.contentType).toBe('application/pdf');
    expect(isSource(answer.source) || answer.source instanceof ReadableStream).toBe(true);
    const body = answer.source;
    expect(body instanceof Uint8Array ? '' : await bytesOf(body instanceof ReadableStream ? streamChunks(body) : body)).toBe(EXPECTED);

    expect(vendor.attioRequests.map((request) => [request.url, request.headers.authorization])).toEqual([['/v2/files/f-1/download', `Bearer ${TOKEN}`]]);
    expect(vendor.signedRequests).toHaveLength(1);
    expect(vendor.signedRequests[0]?.headers.authorization).toBeUndefined();
    expect(vendor.signedRequests[0]?.url).toBe(`/blob/f-1?X-Signature=${SIGNATURE}`);
    // The first request asks not to be redirected for it; a component's fetch never follows.
    expect(seen[0]?.redirect).toBe('manual');
  });

  it('cut short by the signed link, fails when read', async () => {
    vendor.cutSignedAt = 2 * 1024 * 1024;
    const answer = await moduleOver(vendor.attio).resolveFileRef?.({ ref });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');
    const body = answer.source;
    if (body instanceof Uint8Array) throw new Error('the answer is a stream');

    await expect(bytesOf(body instanceof ReadableStream ? streamChunks(body) : body)).rejects.toThrow(/terminated/);
  });
});

async function* streamChunks(stream: ReadableStream<Uint8Array>): AsyncGenerator<Uint8Array> {
  const reader = stream.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    yield value;
  }
}

/** Every text a failure carries: its message, its stack and those of its causes. */
function textsOf(error: unknown): string {
  const texts: string[] = [];
  const seen = new Set<unknown>();
  for (let current: unknown = error; current !== undefined && current !== null && !seen.has(current); current = current instanceof Error ? current.cause : undefined) {
    seen.add(current);
    texts.push(current instanceof Error ? `${current.name} ${current.message} ${current.stack ?? ''}` : String(current));
  }
  return texts.join('\n');
}

describe('the link a download follows', () => {
  it.each([
    ['an http link on another host', 'http://files.example.test/blob/f-1?X-Signature=' + SIGNATURE, 'files.example.test', 'uses http'],
    ['a relative link', '/blob/f-1?X-Signature=' + SIGNATURE, 'relative', 'relative'],
    ['a link of another scheme', 'ftp://files.example.test/blob/f-1?X-Signature=' + SIGNATURE, 'files.example.test', 'uses ftp'],
  ])('refuses %s by name and makes no second request', async (_name, location, named, why) => {
    vendor.location = location;
    const error = await clientOver(vendor.attio).downloadFile({ fileId: 'f-1' }).then(
      () => undefined,
      (caught: unknown) => caught,
    );
    if (!(error instanceof Error)) throw new Error('the download was expected to fail');
    expect(error.message).toContain(named);
    expect(error.message).toContain(why);
    expect(error.message).not.toContain(SIGNATURE);
    expect(error.message).not.toContain('/blob');
    expect(vendor.signedRequests).toHaveLength(0);
    expect(vendor.attioRequests).toHaveLength(1);
  });

  it('follows a link on the base URL host in the base URL scheme', async () => {
    vendor.location = `${vendor.attio}/v2/files/f-1/download`;
    vendor.downloadStatus = undefined;
    const error = await clientOver(vendor.attio).downloadFile({ fileId: 'f-1' }).then(
      () => undefined,
      (caught: unknown) => caught,
    );
    // The stand answers its own download route with a redirect again, which the module refuses as a second redirect: the request was made.
    expect(String(error)).toContain('a redirect the module does not follow');
    expect(vendor.attioRequests).toHaveLength(2);
  });
});

describe('no secret in any text', () => {
  const ref: FileRef = { __brand: 'FileRef', name: 'report.pdf', source: { adapterType: 'attio', handle: 'f-1' } };
  const forbidden = (): string[] => [TOKEN, SIGNATURE, 'X-Signature'];

  async function failureOf(run: () => Promise<unknown>): Promise<string> {
    const error = await run().then(
      () => undefined,
      (caught: unknown) => caught,
    );
    if (error === undefined) throw new Error('the download was expected to fail');
    return textsOf(error);
  }

  it.each([
    ['Attio answers 404 and echoes the token', (): void => void (vendor.downloadStatus = 404)],
    ['the signed link answers 500 every time', (): void => void (vendor.signedStatus = 500)],
    ['the signed link answers 403', (): void => void (vendor.signedStatus = 403)],
    ['the signed link redirects again', (): void => void (vendor.signedRedirects = true)],
  ])('%s', async (_name, arrange) => {
    arrange();
    const text = await failureOf(() => clientOver(vendor.attio).downloadFile({ fileId: 'f-1' }));
    for (const secret of forbidden()) expect(text).not.toContain(secret);
    expect(text).toContain('Attio file download failed');
  });

  it('a first request that fails with the token in its text and in its cause', async () => {
    const failing = new AttioAPIClient(
      { accessToken: TOKEN, baseUrl: vendor.attio },
      {
        fetch: async () => {
          throw new Error(`connection reset for Bearer ${TOKEN}`, { cause: new Error(`inner ${TOKEN} ${vendor.attio}/v2/files/f-1/download?X-Signature=${SIGNATURE}`) });
        },
        retry: noWaiting,
      },
    );
    const text = await failureOf(() => failing.downloadFile({ fileId: 'f-1' }));
    for (const secret of forbidden()) expect(text).not.toContain(secret);
    expect(text).toContain('Attio file download failed');
  });

  it('a request the host refuses, whose text holds the whole link', async () => {
    const refusing = new AttioAPIClient(
      { accessToken: TOKEN, baseUrl: vendor.attio },
      {
        fetch: async (input) => {
          const url = String(input);
          if (url.startsWith(vendor.attio)) return new Response(null, { status: 302, headers: { location: `https://signed.example.test/blob?X-Signature=${SIGNATURE}` } });
          throw new Error(`this module may not reach ${url}: the host refused the request`);
        },
        retry: noWaiting,
      },
    );
    const text = await failureOf(() => refusing.downloadFile({ fileId: 'f-1' }));
    for (const secret of forbidden()) expect(text).not.toContain(secret);
    expect(text).toContain('signed.example.test');
  });
});

describe('the module', () => {
  it('declares resolveFileRef and the files capability', () => {
    const manifest = moduleManifest(loadedModule(attioModule, lentContext({
      tenant: 'team-1',
      credential: { name: 'attio_token', fields: async () => ({ accessToken: TOKEN }), update: async () => {} },
      log: quiet,
      files: stored,
      kv: refusingKv('no kv'),
      validateResults: true,
    })));
    expect(manifest.methods).toContain('resolveFileRef');
    expect(packageJson.lf.capabilities).toEqual(['files']);
    expect(packageJson.lf.component).toBe('dist/attio.wasm');
  });

  const sources = readdirSync(join(__dirname, '..')).filter((name) => name.endsWith('.ts') && !name.endsWith('.d.ts'));

  it.each(sources)('%s imports no Node stream, Blob or form', (name) => {
    const text = readFileSync(join(__dirname, '..', name), 'utf8');
    expect(text).not.toMatch(/node:stream|new FormData|new Blob/);
  });

  /** The code that moves a file's bytes: no read of a body as a whole may appear in it. */
  const fileCode: { file: string; opening: string; closing: string }[] = [
    { file: 'api_client.ts', opening: '  async downloadFile(', closing: '\n  }\n' },
    { file: 'api_client.ts', opening: '  private signedLinkOf(', closing: '\n  }\n' },
    { file: 'api_client.ts', opening: '  private async followSignedLink(', closing: '\n  }\n' },
    { file: 'api_client.ts', opening: '  async uploadFile(', closing: '\n  }\n' },
    { file: 'adapter.ts', opening: '  async download(', closing: '\n  }\n' },
    { file: 'adapter.ts', opening: '  private async uploadFileRefs(', closing: '\n  }\n' },
    { file: 'adapter.ts', opening: '  private async createFileFromWrite(', closing: '\n  }\n' },
    { file: 'adapter.ts', opening: 'function fileUploadOf(', closing: '\n}\n' },
    { file: 'attio_module.ts', opening: 'export function handedFileStream(', closing: '\n}\n' },
  ];

  it.each(fileCode)('$opening in $file reads no file body as a whole', ({ file, opening, closing }) => {
    const text = readFileSync(join(__dirname, '..', file), 'utf8');
    const start = text.indexOf(opening);
    expect(start).toBeGreaterThanOrEqual(0);
    const code = text.slice(start, text.indexOf(closing, start));
    expect(code.length).toBeGreaterThan(opening.length);
    expect(code).not.toMatch(/\.(text|blob|bytes|arrayBuffer|formData)\(|Buffer\.concat|collect\(/);
  });
});
