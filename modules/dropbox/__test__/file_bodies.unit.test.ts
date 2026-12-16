// A file's bytes move through the host as a stream: a download is handed on without being collected, and an upload is
// sent from a source opened again for each attempt, with its length declared. Each test runs the module over a
// Dropbox stand-in on loopback and a stand-in for the host's files that keeps what it was given by its SHA-256.

import { createHash } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { join } from 'node:path';

import type { FileRef, WriteInput } from 'engine-contracts';
import type { FileBytes, ModuleFileStreams, PutFileInput } from 'module-kit/define';
import { lentContext } from 'module-kit/in_process';
import type { StreamingRequestInit } from 'module-kit/request_body';

import { DropboxClient } from '../api_client';
import { dropboxModule } from '../index';

// 20 MiB moves through several streams in each test; the default of 5 seconds is too short on a busy machine.
jest.setTimeout(60_000);

const TWENTY_MIB = 20 * 1024 * 1024;
const CHUNK = 65_536;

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

const EXPECTED = sha256Of(pattern(TWENTY_MIB));

interface Upload {
  length: string | undefined;
  received: number;
  sha256: string;
}

interface Vendor {
  base: string;
  uploads: Upload[];
  /** Answer the next upload with 429 once, after reading its body. */
  slowDownOnce: boolean;
  /** Answer downloads with only this many bytes of the 20 MiB they declare, then drop the connection. */
  cutDownloadAt: number | undefined;
  /** How many times the link the host put on a vendor's file was fetched. */
  linkFetches: number;
  stop(): Promise<void>;
}

async function vendor(): Promise<Vendor> {
  const state: Vendor = {
    base: '',
    uploads: [],
    slowDownOnce: false,
    cutDownloadAt: undefined,
    linkFetches: 0,
    stop: async () => undefined,
  };
  const handle = async (request: IncomingMessage, response: ServerResponse) => {
    if (request.url === '/2/files/upload') {
      const hash = createHash('sha256');
      let received = 0;
      for await (const chunk of request) {
        hash.update(chunk);
        received += chunk.length;
      }
      state.uploads.push({ length: request.headers['content-length'], received, sha256: hash.digest('hex') });
      if (state.slowDownOnce) {
        state.slowDownOnce = false;
        response.writeHead(429).end('slow down');
        return;
      }
      response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ path_display: '/stored.bin' }));
      return;
    }
    if (request.url === '/exposed') {
      state.linkFetches += 1;
      response.writeHead(200, { 'content-length': String(TWENTY_MIB) });
      for (const chunk of pattern(TWENTY_MIB)) if (!response.write(chunk)) await new Promise((drained) => response.once('drain', drained));
      response.end();
      return;
    }
    if (request.url === '/2/files/download') {
      request.resume();
      response.writeHead(200, { 'content-type': 'application/octet-stream', 'content-length': String(TWENTY_MIB) });
      let sent = 0;
      for (const chunk of pattern(TWENTY_MIB)) {
        if (state.cutDownloadAt !== undefined && sent >= state.cutDownloadAt) {
          response.destroy();
          return;
        }
        sent += chunk.length;
        if (!response.write(chunk)) await new Promise((drained) => response.once('drain', drained));
      }
      response.end();
      return;
    }
    response.writeHead(404).end();
  };
  const server: Server = createServer((request, response) => void handle(request, response));
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the stand-in did not listen on a port');
  state.base = `http://127.0.0.1:${address.port}`;
  state.stop = () => new Promise<void>((closed) => (server.closeAllConnections(), server.close(() => closed())));
  return state;
}

/** The host's files, kept by SHA-256 and chunk count: what a put was handed and what each read gave back. */
function hostFiles(): { files: ModuleFileStreams; stored: Map<string, Uint8Array[]>; opened: string[]; putSources: FileBytes[] } {
  const stored = new Map<string, Uint8Array[]>();
  const opened: string[] = [];
  const putSources: FileBytes[] = [];
  const files: ModuleFileStreams = {
    async put(source: FileBytes, input: PutFileInput): Promise<FileRef> {
      putSources.push(source);
      const chunks: Uint8Array[] = [];
      if (source instanceof Uint8Array) chunks.push(source);
      else for await (const chunk of source instanceof ReadableStream ? streamChunks(source) : source) chunks.push(chunk);
      const arrived = chunks.reduce((sum, chunk) => sum + chunk.length, 0);
      if (input.size !== undefined && arrived !== input.size) throw new Error(`the file "${input.name}" was declared to be ${input.size} bytes, but ${arrived} arrived`);
      const handle = `stored-${stored.size}`;
      stored.set(handle, chunks);
      return { __brand: 'FileRef', name: input.name, contentType: input.contentType, size: arrived, source: { adapterType: 'host', handle } };
    },
    async *read(file: FileRef): AsyncGenerator<Uint8Array> {
      const handle = file.source !== undefined && 'handle' in file.source ? file.source.handle : '';
      opened.push(handle);
      for (const chunk of stored.get(handle) ?? []) yield chunk;
    },
  };
  return { files, stored, opened, putSources };
}

async function* streamChunks(stream: ReadableStream<Uint8Array>): AsyncGenerator<Uint8Array> {
  const reader = stream.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    yield value;
  }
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

function isSource(body: unknown): body is AsyncIterable<Uint8Array> {
  return typeof body === 'object' && body !== null && Symbol.asyncIterator in body;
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

function moduleOver(options: { base: string; files: ModuleFileStreams; seen: StreamingRequestInit[] }) {
  const adapter = dropboxModule.create(
    lentContext({
      tenant: 'team-1',
      credential: { name: 'dropbox', fields: async () => ({ access_token: 'token' }), update: async () => {} },
      fetch: streamingFetch(options.seen),
      log: quiet,
      files: options.files,
      kv: { get: async () => undefined, set: async () => {}, delete: async () => {}, list: async () => [], compareAndSet: async () => false },
      baseUrlOverride: options.base,
      validateResults: false,
    }),
  );
  return adapter;
}

/** The 20 MiB file as the host holds it, stored the way a download would be. */
async function storedTwentyMib(host: ReturnType<typeof hostFiles>): Promise<FileRef> {
  return host.files.put(
    (async function* () {
      yield* pattern(TWENTY_MIB);
    })(),
    { name: 'big.bin', contentType: 'application/octet-stream', size: TWENTY_MIB },
  );
}

function uploadOf(file: FileRef): WriteInput {
  return { recordType: 'File', fields: { name: 'big.bin', file }, mutationContext: { source: { type: 'user_edit', adapterType: 'kg' }, occurredAt: '2026-12-16T00:00:00.000Z' } };
}

let dropbox: Vendor;
beforeEach(async () => {
  dropbox = await vendor();
});
afterEach(async () => dropbox.stop());

describe('an upload', () => {
  it('sends a 20 MiB stored file in one request that declares its length, and Dropbox holds the same bytes', async () => {
    const host = hostFiles();
    const seen: StreamingRequestInit[] = [];
    const adapter = moduleOver({ base: dropbox.base, files: host.files, seen });
    const file = await storedTwentyMib(host);

    const result = await adapter.createRecord(uploadOf(file));

    expect(result.externalId).toBe('/stored.bin');
    expect(dropbox.uploads).toEqual([{ length: String(TWENTY_MIB), received: TWENTY_MIB, sha256: EXPECTED }]);
    // The body the module handed to fetch is a function that opens the host's stream, not bytes.
    expect(typeof seen[0]?.body).toBe('function');
  });

  it('after a 429 opens the file again and sends all of it, with the full length each time', async () => {
    const host = hostFiles();
    const adapter = moduleOver({ base: dropbox.base, files: host.files, seen: [] });
    const file = await storedTwentyMib(host);
    dropbox.slowDownOnce = true;

    await adapter.createRecord(uploadOf(file));

    expect(dropbox.uploads).toEqual([
      { length: String(TWENTY_MIB), received: TWENTY_MIB, sha256: EXPECTED },
      { length: String(TWENTY_MIB), received: TWENTY_MIB, sha256: EXPECTED },
    ]);
    expect(host.opened).toHaveLength(2);
  });

  it('of a file Dropbox holds, which the host put a link on, fetches the link anew for each send and never reads the store', async () => {
    const host = hostFiles();
    const adapter = moduleOver({ base: dropbox.base, files: host.files, seen: [] });
    const held: FileRef = { __brand: 'FileRef', name: 'big.bin', size: TWENTY_MIB, source: { adapterType: 'dropbox', handle: '/big.bin' }, url: `${dropbox.base}/exposed` };
    dropbox.slowDownOnce = true;

    await adapter.createRecord(uploadOf(held));

    expect(dropbox.uploads.map((upload) => [upload.length, upload.sha256])).toEqual([[String(TWENTY_MIB), EXPECTED], [String(TWENTY_MIB), EXPECTED]]);
    expect(dropbox.linkFetches).toBe(2);
    expect(host.opened).toEqual([]);
  });

  it('a body that can be read once is refused by the kit, after the first send and not sent again', async () => {
    const client = new DropboxClient('token', { baseUrl: dropbox.base, fetch: streamingFetch([]) });
    dropbox.slowDownOnce = true;
    const once = (async function* () {
      yield* pattern(1024 * 1024);
    })();

    await expect(client.uploadStream({ name: 'once.bin', parentPath: '', body: once, length: 1024 * 1024 })).rejects.toThrow(
      'HTTP 429 (the request body can be read only once, so it could not be sent again)',
    );
    expect(dropbox.uploads).toHaveLength(1);
  });
});

describe('a download', () => {
  it('hands the response body to the host as a stream with its length, and the host stores the same 20 MiB', async () => {
    const host = hostFiles();
    const adapter = moduleOver({ base: dropbox.base, files: host.files, seen: [] });
    const ref: FileRef = { __brand: 'FileRef', name: 'big.bin', source: { adapterType: 'dropbox', handle: '/big.bin' } };

    const answer = await adapter.resolveFileRef?.({ ref });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');
    expect(answer.source).toBeInstanceOf(ReadableStream);
    expect(answer.size).toBe(TWENTY_MIB);
    // What the kit does with the answer: it stores the source through the host's put.
    const stored = await host.files.put(answer.source, { name: 'big.bin', contentType: 'application/octet-stream', size: answer.size });

    expect(host.putSources[0]).toBe(answer.source);
    expect(sha256Of(host.stored.get(stored.source !== undefined && 'handle' in stored.source ? stored.source.handle : '') ?? [])).toBe(EXPECTED);
  });

  it('cut short by Dropbox, fails by name when read and stores nothing', async () => {
    const host = hostFiles();
    const adapter = moduleOver({ base: dropbox.base, files: host.files, seen: [] });
    dropbox.cutDownloadAt = 5 * 1024 * 1024;
    const ref: FileRef = { __brand: 'FileRef', name: 'big.bin', source: { adapterType: 'dropbox', handle: '/big.bin' } };

    const answer = await adapter.resolveFileRef?.({ ref });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');

    await expect(host.files.put(answer.source, { name: 'big.bin', contentType: 'application/octet-stream', size: answer.size })).rejects.toThrow();
    expect(host.stored.size).toBe(0);
  });
});

describe('the module collects no file body', () => {
  const sources = readdirSync(join(__dirname, '..')).filter((name) => name.endsWith('.ts') && !name.endsWith('.d.ts'));

  it.each(sources)('%s has no read of a body into one buffer', (name) => {
    const text = readFileSync(join(__dirname, '..', name), 'utf8');
    expect(text).not.toMatch(/arrayBuffer\(|Buffer\.concat|collect\(|node:stream/);
  });
});
