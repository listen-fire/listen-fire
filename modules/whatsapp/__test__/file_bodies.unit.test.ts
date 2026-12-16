// A file's bytes move through the host as a stream. A download answers Meta's response body and the size Meta
// describes, and the kit stores it. An upload is one multipart part of known length, its source opened again for each
// attempt. The success tests run the module over a Meta stand-in on loopback and a stand-in for the host's files that
// keeps what it was given by its SHA-256; the failure tests give the module a scripted fetch, so a retry costs no time.

import { createHash } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { join } from 'node:path';

import type { FileRef } from 'engine-contracts';
import type { FileBytes, ModuleFileStreams, PutFileInput } from 'module-kit/define';
import type { RequestBodySource } from 'module-kit/request_body';
import { POLICY_REFUSAL_CODE, RetriesExhaustedError } from 'module-kit/retry_fetch';
import { fileValue, ownedFileSource } from 'movement-engine/public/adapter';

import { whatsappModule } from '../index';
import { downloadMetaMedia } from '../media_download';
import { whatsappNumbers } from '../client';
import packageJson from '../package.json';
import { maskedError, maskerFor } from '../secret_text';
import { isChunks, loadedWhatsapp, refusingStreams } from './loaded';

jest.setTimeout(60_000);
afterEach(() => jest.useRealTimers());

const TOKEN = 'EAAG-SECRET-access-token';
const SIGNATURE = 'SECRET-SIGNATURE-123';
const EIGHT_MB = 8 * 1024 * 1024;
const CHUNK = 65_536;
const PHONE = 'PN-1';

/** Byte i of a test file: a repeating pattern that no shorter or reordered copy matches. */
function* pattern(total: number): Generator<Uint8Array> {
  for (let at = 0; at < total; at += CHUNK) {
    yield Uint8Array.from({ length: Math.min(CHUNK, total - at) }, (_, i) => ((at + i) * 7 + Math.floor((at + i) / 251)) % 256);
  }
}

async function* asyncOf(chunks: Iterable<Uint8Array>): AsyncGenerator<Uint8Array> {
  for (const chunk of chunks) yield chunk;
}

function sha256Of(chunks: Iterable<Uint8Array>): string {
  const hash = createHash('sha256');
  for (const chunk of chunks) hash.update(chunk);
  return hash.digest('hex');
}

/** A fetch that sends a body given as a function that opens a source, as a component's fetch does; the standard fetch takes a stream. */
const sendingFetch: typeof fetch = (input, init) => {
  const body: unknown = init === undefined ? undefined : Reflect.get(init, 'body');
  if (typeof body !== 'function') return fetch(input, init);
  const opened: unknown = Reflect.apply(body, undefined, []);
  if (!isChunks(opened)) throw new Error('the test fetch was given a body it cannot send');
  const chunks = opened[Symbol.asyncIterator]();
  const stream = new ReadableStream<Uint8Array>({
    async pull(controller) {
      const next = await chunks.next();
      if (next.done === true) controller.close();
      else controller.enqueue(next.value);
    },
  });
  return fetch(input, Object.assign({}, init, { body: stream, duplex: 'half' }));
};

interface Upload {
  fileName: string;
  contentType: string;
  fields: Record<string, string>;
  partLength: number;
  partSha256: string;
  requestLength: number;
  contentLength: string | undefined;
}

interface Seen {
  method: string;
  url: string;
  authorization: string | undefined;
}

/** What the multipart form held: its fields, and the one file part by length and SHA-256. */
function parsedForm(contentType: string, body: Buffer): Omit<Upload, 'requestLength' | 'contentLength'> {
  const boundary = /boundary=(.+)$/.exec(contentType)?.[1];
  if (boundary === undefined) throw new Error(`no boundary in ${contentType}`);
  const delimiter = Buffer.from(`--${boundary}`);
  const fields: Record<string, string> = {};
  let file: { fileName: string; contentType: string; bytes: Buffer } | undefined;
  let at = body.indexOf(delimiter);
  while (at !== -1) {
    const next = body.indexOf(delimiter, at + delimiter.length);
    if (next === -1) break;
    const part = body.subarray(at + delimiter.length + 2, next - 2);
    const split = part.indexOf('\r\n\r\n');
    const head = part.subarray(0, split).toString('utf8');
    const content = part.subarray(split + 4);
    const name = /name="([^"]*)"/.exec(head)?.[1] ?? '';
    const fileName = /filename="([^"]*)"/.exec(head)?.[1];
    if (fileName === undefined) fields[name] = content.toString('utf8');
    else file = { fileName, contentType: /Content-Type: (.+)/.exec(head)?.[1] ?? '', bytes: content };
    at = next;
  }
  if (file === undefined) throw new Error('the form held no file part');
  return { fileName: file.fileName, contentType: file.contentType, fields, partLength: file.bytes.length, partSha256: sha256Of([file.bytes]) };
}

interface Meta {
  /** The Graph base URL the module is given. */
  graph: string;
  /** The media Meta describes by id: what it states, and the bytes behind the link. */
  media: Map<string, { size: number; total: number; mimeType: string }>;
  requests: Seen[];
  uploads: Upload[];
  sends: unknown[];
  /** An upload answers 429 this many times before it is accepted. */
  slowDownUploads: number;
  /** When set, the send that follows an upload answers this status and sends nothing. */
  sendStatus?: number;
  stop(): Promise<void>;
}

async function meta(): Promise<Meta> {
  const state: Meta = { graph: '', media: new Map(), requests: [], uploads: [], sends: [], slowDownUploads: 0, stop: async () => undefined };
  const handle = async (request: IncomingMessage, response: ServerResponse) => {
    const url = request.url ?? '';
    const authorization = request.headers.authorization;
    state.requests.push({ method: request.method ?? '', url, authorization });
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(Buffer.from(chunk));
    const body = Buffer.concat(chunks);
    const json = (status: number, value: unknown) => response.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(value));
    if (request.method === 'GET' && url.startsWith('/v19.0/')) {
      const id = decodeURIComponent(url.slice('/v19.0/'.length));
      const held = state.media.get(id);
      if (authorization !== `Bearer ${TOKEN}`) return void json(401, { error: { message: 'no token' } });
      if (held === undefined) return void json(404, { error: { message: 'no media' } });
      return void json(200, { messaging_product: 'whatsapp', id, url: `${state.graph.replace('/v19.0', '')}/lookaside/${encodeURIComponent(id)}?sig=${SIGNATURE}`, mime_type: held.mimeType, file_size: held.size });
    }
    if (request.method === 'GET' && url.startsWith('/lookaside/')) {
      const id = decodeURIComponent(url.slice('/lookaside/'.length).split('?')[0] ?? '');
      const held = state.media.get(id);
      if (authorization !== `Bearer ${TOKEN}`) return void json(401, { error: { message: 'no token' } });
      if (held === undefined) return void json(404, { error: { message: 'no media' } });
      response.writeHead(200, { 'content-type': held.mimeType, 'content-length': String(held.total) });
      for (const chunk of pattern(held.total)) if (!response.write(chunk)) await new Promise((drained) => response.once('drain', drained));
      return void response.end();
    }
    if (request.method === 'POST' && url === `/v19.0/${PHONE}/media`) {
      if (authorization !== `Bearer ${TOKEN}`) return void json(401, { error: { message: 'no token' } });
      if (state.slowDownUploads > 0) {
        state.slowDownUploads -= 1;
        response.writeHead(429, { 'retry-after': '1' }).end();
        return;
      }
      state.uploads.push({ ...parsedForm(String(request.headers['content-type']), body), requestLength: body.length, contentLength: request.headers['content-length'] });
      return void json(200, { id: `MEDIA-UP-${state.uploads.length}` });
    }
    if (request.method === 'POST' && url === `/v19.0/${PHONE}/messages`) {
      if (state.sendStatus !== undefined) return void json(state.sendStatus, { error: { message: 'the send was refused' } });
      state.sends.push(JSON.parse(body.toString('utf8')));
      return void json(200, { messaging_product: 'whatsapp', messages: [{ id: `wamid.OUT-${state.sends.length}` }] });
    }
    response.writeHead(404).end();
  };
  const server: Server = createServer((request, response) => void handle(request, response));
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the stand-in did not listen on a port');
  state.graph = `http://127.0.0.1:${address.port}/v19.0`;
  state.stop = () => new Promise<void>((closed) => (server.closeAllConnections(), server.close(() => closed())));
  return state;
}

async function* streamChunks(stream: ReadableStream<Uint8Array>): AsyncGenerator<Uint8Array> {
  const reader = stream.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    yield value;
  }
}

/** The host's files, kept by SHA-256 and chunk count: what a put was handed, and what a read of a stored file gives. A put whose bytes are not the declared size fails by name, as the host's does. */
function hostFiles(options: { reads?: { total: number } } = {}): { files: ModuleFileStreams; stored: Map<string, Uint8Array[]>; putSources: FileBytes[]; opened: FileRef[] } {
  const stored = new Map<string, Uint8Array[]>();
  const putSources: FileBytes[] = [];
  const opened: FileRef[] = [];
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
      opened.push(file);
      if (options.reads === undefined) throw new Error('this test reads no stored file');
      yield* pattern(options.reads.total);
    },
  };
  return { files, stored, putSources, opened };
}

interface Logged {
  lines: string[];
  log: { debug(line: string): void; info(line: string): void; warn(line: string): void; error(line: string): void };
}

function logging(): Logged {
  const lines: string[] = [];
  const keep = (line: string, extra?: unknown) => void lines.push(extra === undefined ? line : `${line} ${JSON.stringify(extra)}`);
  return { lines, log: { debug: keep, info: keep, warn: keep, error: keep } };
}

function moduleOver(options: { base: string; files: ModuleFileStreams; logged: Logged; fetchImpl?: typeof fetch; fields?: Record<string, string> }) {
  return loadedWhatsapp(whatsappModule, {
    tenant: 'team-1',
    credential: { name: 'whatsapp', fields: async () => ({ accessToken: TOKEN, phoneNumberId: PHONE, twilioAccountSid: 'AC1', ...options.fields }), update: async () => {} },
    fetch: options.fetchImpl ?? sendingFetch,
    log: options.logged.log,
    files: options.files,
    kv: { get: async () => undefined, set: async () => {}, delete: async () => {}, list: async () => [], compareAndSet: async () => false },
    baseUrlOverride: options.base,
  }).adapter;
}

const media = (id: string): FileRef => ({ __brand: 'FileRef', name: `${id}.pdf`, source: ownedFileSource({ adapterType: 'whatsapp', handle: `meta-media:${id}` }) });

/** Every text an outcome holds: each message, name, stack and own property down the causes. */
function textsOf(outcome: unknown): string[] {
  const texts: string[] = [];
  for (let e: unknown = outcome, depth = 0; e instanceof Error && depth < 8; e = e.cause, depth++) {
    texts.push(`${e.name}: ${e.message}`, e.stack ?? '');
    for (const key of Object.getOwnPropertyNames(e)) if (key !== 'cause') texts.push(JSON.stringify(Reflect.get(e, key)) ?? '');
  }
  return texts;
}

function expectNoSecrets(texts: string[]): void {
  for (const text of texts) {
    expect(text).not.toContain(TOKEN);
    expect(text).not.toContain('SECRET-access-token');
    expect(text).not.toContain(SIGNATURE);
    expect(text).not.toContain('?sig=');
  }
}

type Adapter = ReturnType<typeof moduleOver>;

/** Runs what the module does with the media to its end: the answer, then the host storing it. */
async function downloadedAndStored(adapter: Adapter, host: ReturnType<typeof hostFiles>, id: string): Promise<{ answer?: Awaited<ReturnType<NonNullable<Adapter['resolveFileRef']>>>; error?: unknown }> {
  try {
    const answer = await adapter.resolveFileRef?.({ ref: media(id) });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');
    await host.files.put(answer.source, { name: `${id}.pdf`, contentType: answer.contentType ?? 'application/octet-stream', ...(answer.size === undefined ? {} : { size: answer.size }) });
    return { answer };
  } catch (error) {
    return { error };
  }
}

let vendor: Meta;
beforeEach(async () => {
  vendor = await meta();
});
afterEach(async () => vendor.stop());

describe('an inbound document', () => {
  it.each([
    ['a small file', 1_234],
    ['a file of 16 MiB', 16 * 1024 * 1024],
  ])('of %s is read from Meta by its id and stored by the host with the same bytes', async (_name, total) => {
    vendor.media.set('MEDIA-1', { size: total, total, mimeType: 'application/pdf' });
    const host = hostFiles();
    const adapter = moduleOver({ base: vendor.graph, files: host.files, logged: logging() });

    const answer = await adapter.resolveFileRef?.({ ref: media('MEDIA-1') });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');
    expect(answer.size).toBe(total);
    expect(answer.contentType).toBe('application/pdf');
    // The answer holds the body to store and the file's facts, and no link for the host to fetch.
    expect(Object.keys(answer).sort()).toEqual(['contentType', 'size', 'source']);

    // What the kit does with the answer: it stores the source through the host's put.
    const stored = await host.files.put(answer.source, { name: 'MEDIA-1.pdf', contentType: 'application/pdf', size: answer.size ?? 0 });
    expect(host.putSources[0]).toBe(answer.source);
    expect(sha256Of(host.stored.get(stored.source !== undefined && 'handle' in stored.source ? stored.source.handle : '') ?? [])).toBe(sha256Of(pattern(total)));
  });

  it('is described by id, and the link it names is fetched, each with the token and nowhere else', async () => {
    vendor.media.set('MEDIA-1', { size: 10, total: 10, mimeType: 'application/pdf' });
    const host = hostFiles();
    await downloadedAndStored(moduleOver({ base: vendor.graph, files: host.files, logged: logging() }), host, 'MEDIA-1');
    expect(vendor.requests.map((request) => [request.method, request.url.split('?')[0], request.authorization])).toEqual([
      ['GET', '/v19.0/MEDIA-1', `Bearer ${TOKEN}`],
      ['GET', '/lookaside/MEDIA-1', `Bearer ${TOKEN}`],
    ]);
  });

  it('whose size Meta describes wrongly fails by name when the host stores it, and nothing is stored', async () => {
    vendor.media.set('MEDIA-1', { size: 1_000, total: 600, mimeType: 'application/pdf' });
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: vendor.graph, files: host.files, logged }), host, 'MEDIA-1');
    expect(textsOf(outcome.error).join('\n')).toContain('was declared to be 1000 bytes, but 600 arrived');
    expect(host.stored.size).toBe(0);
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('is refused by name when its link is on a host the module does not send the token to, and no request is made to that host', async () => {
    const requests: string[] = [];
    const fetchImpl: typeof fetch = async (input) => {
      requests.push(String(input));
      return new Response(JSON.stringify({ url: `https://elsewhere.example/lookaside/MEDIA-1?sig=${SIGNATURE}`, file_size: 10 }));
    };
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'https://graph.facebook.com/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    expect(requests).toEqual(['https://graph.facebook.com/v19.0/MEDIA-1']);
    const message = outcome.error instanceof Error ? outcome.error.message : '';
    expect(message).toContain('elsewhere.example');
    expect(message).toContain('graph.facebook.com');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('is refused when its link is on the host of the Twilio API, which is reachable for Twilio media and is not Meta\'s', async () => {
    const requests: string[] = [];
    const fetchImpl: typeof fetch = async (input) => {
      requests.push(String(input));
      return new Response(JSON.stringify({ url: 'https://api.twilio.com/2010-04-01/x', file_size: 10 }));
    };
    const host = hostFiles();
    const outcome = await downloadedAndStored(moduleOver({ base: 'https://graph.facebook.com/v19.0', files: host.files, logged: logging(), fetchImpl }), host, 'MEDIA-1');
    expect(requests).toHaveLength(1);
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('api.twilio.com');
  });

  it('is not followed through a redirect from the link, which would carry the token', async () => {
    const requests: Array<{ url: string; authorization: string | null }> = [];
    const fetchImpl: typeof fetch = async (input, init) => {
      requests.push({ url: String(input), authorization: new Headers(init?.headers).get('authorization') });
      if (requests.length === 1) return new Response(JSON.stringify({ url: 'https://graph.facebook.com/media/MEDIA-1', file_size: 10 }));
      return new Response(null, { status: 302, headers: { location: 'https://cdn.example/MEDIA-1' } });
    };
    const host = hostFiles();
    const outcome = await downloadedAndStored(moduleOver({ base: 'https://graph.facebook.com/v19.0', files: host.files, logged: logging(), fetchImpl }), host, 'MEDIA-1');
    expect(requests).toHaveLength(2);
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('answered 302, a redirect this module does not follow');
  });

  it.each([
    ['http on the declared host', 'http://graph.facebook.com/lookaside/MEDIA-1'],
    ['another port on the declared host', 'https://graph.facebook.com:8443/lookaside/MEDIA-1'],
    ['user info before another host', 'https://graph.facebook.com@other.example/lookaside/MEDIA-1'],
    ['user info on the declared host', 'https://user:pw@graph.facebook.com/lookaside/MEDIA-1'],
    ['a host that only starts with the declared one', 'https://graph.facebook.com.other.example/lookaside/MEDIA-1'],
    ['the declared host with a trailing dot', 'https://graph.facebook.com./lookaside/MEDIA-1'],
  ])('is refused when its link is %s, with no request beyond the description and no token in any text', async (_name, link) => {
    const requests: string[] = [];
    const fetchImpl: typeof fetch = async (input) => {
      requests.push(String(input));
      return new Response(JSON.stringify({ url: `${link}?sig=${SIGNATURE}`, file_size: 10 }));
    };
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'https://graph.facebook.com/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    expect(requests).toEqual(['https://graph.facebook.com/v19.0/MEDIA-1']);
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('does not send the access token to');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('asks for its description without following a redirect, and refuses one by name with no second request', async () => {
    const requests: Array<{ url: string; redirect: RequestRedirect | undefined }> = [];
    const fetchImpl: typeof fetch = async (input, init) => {
      requests.push({ url: String(input), redirect: init?.redirect });
      return new Response(null, { status: 302, headers: { location: 'https://cdn.example/MEDIA-1' } });
    };
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'https://graph.facebook.com/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    expect(requests).toEqual([{ url: 'https://graph.facebook.com/v19.0/MEDIA-1', redirect: 'manual' }]);
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('answered 302, a redirect this module does not follow');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('on a second allowed host gets the token over https, and only on the hosts it is given', async () => {
    const seen: Array<{ url: string; authorization: string | null }> = [];
    const fetchImpl: typeof fetch = async (input, init) => {
      seen.push({ url: String(input), authorization: new Headers(init?.headers).get('authorization') });
      if (seen.length === 1) return new Response(JSON.stringify({ url: 'https://media.example/MEDIA-1', file_size: 3 }));
      return new Response(new Uint8Array([1, 2, 3]), { headers: { 'content-type': 'image/png' } });
    };
    const config = { graphBaseUrl: 'https://graph.facebook.com/v19.0', accessToken: TOKEN, fetch: fetchImpl };
    const answer = await downloadMetaMedia({ ...config, reaches: ['graph.facebook.com', 'media.example'] }, 'MEDIA-1');
    expect(answer.size).toBe(3);
    expect(seen.map((request) => [request.url, request.authorization])).toEqual([
      ['https://graph.facebook.com/v19.0/MEDIA-1', `Bearer ${TOKEN}`],
      ['https://media.example/MEDIA-1', `Bearer ${TOKEN}`],
    ]);
    seen.length = 0;
    await expect(downloadMetaMedia({ ...config, reaches: ['graph.facebook.com'] }, 'MEDIA-1')).rejects.toThrow('media.example');
    expect(seen).toHaveLength(1);
  });
});

describe('a reply that sends a stored file', () => {
  const reply = (fields: Record<string, unknown>) =>
    ({
      mutationContext: { source: {}, occurredAt: '2026-10-19T00:00:00.000Z' },
      recordType: 'Message',
      fields,
      parentLinks: [{ recordType: 'Message', externalId: 'wamid.IN', edgeName: 'Replies', data: { from: '447700900001' } }],
    }) as never;
  const stored = (size: number | undefined) =>
    fileValue({ __brand: 'FileRef', name: 'deck.pdf', contentType: 'application/pdf', ...(size === undefined ? {} : { size }), source: ownedFileSource({ adapterType: 'host', handle: 'stored-1' }) });

  it('of 8 MB is uploaded as one multipart part, the vendor holds the same bytes, and it is sent by the media id it gave', async () => {
    const host = hostFiles({ reads: { total: EIGHT_MB } });
    const adapter = moduleOver({ base: vendor.graph, files: host.files, logged: logging() });

    const result = await adapter.createRecord(reply({ Body: 'the deck', File: stored(EIGHT_MB) }));

    expect(vendor.uploads).toHaveLength(1);
    const [upload] = vendor.uploads;
    expect(upload?.partLength).toBe(EIGHT_MB);
    expect(upload?.partSha256).toBe(sha256Of(pattern(EIGHT_MB)));
    expect(upload?.fileName).toBe('deck.pdf');
    expect(upload?.contentType).toBe('application/pdf');
    expect(upload?.fields).toEqual({ messaging_product: 'whatsapp', type: 'application/pdf' });
    // The form declares its length before the first byte: the file's bytes and the small parts around them.
    expect(Number(upload?.contentLength)).toBe(upload?.requestLength);
    expect(vendor.sends).toEqual([expect.objectContaining({ type: 'document', document: expect.objectContaining({ id: 'MEDIA-UP-1', caption: 'the deck', filename: 'deck.pdf' }) })]);
    expect(result.externalId).toBe('wamid.OUT-1');
  });

  it('after a 429 opens the file again and sends all of it, with the full length each time', async () => {
    vendor.slowDownUploads = 1;
    const host = hostFiles({ reads: { total: EIGHT_MB } });
    const adapter = moduleOver({ base: vendor.graph, files: host.files, logged: logging() });

    await adapter.createRecord(reply({ Body: 'the deck', File: stored(EIGHT_MB) }));

    // The first request was refused before it was stored, and the second carried the whole file.
    expect(vendor.requests.filter((request) => request.method === 'POST' && request.url.endsWith('/media'))).toHaveLength(2);
    expect(host.opened).toHaveLength(2);
    expect(vendor.uploads.map((upload) => [upload.partLength, upload.partSha256])).toEqual([[EIGHT_MB, sha256Of(pattern(EIGHT_MB))]]);
  });

  it.each([
    [400, 'WriteNotAppliedError'],
    [500, 'WriteMayHaveAppliedError'],
  ])('uploaded, then refused with a %s on the send, fails as %s, and the upload stays at Meta unused', async (status, errorClass) => {
    vendor.sendStatus = status;
    const host = hostFiles({ reads: { total: 100 } });
    const logged = logging();
    const adapter = moduleOver({ base: vendor.graph, files: host.files, logged });
    const outcome = await adapter.createRecord(reply({ Body: 'the deck', File: stored(100) })).catch((error: unknown) => error);
    expect(outcome).toBeInstanceOf(Error);
    expect(outcome instanceof Error ? outcome.name : '').toBe(errorClass);
    expect(vendor.uploads).toHaveLength(1);
    expect(vendor.sends).toEqual([]);
    expectNoSecrets([...textsOf(outcome), ...logged.lines]);
  });

  it('with no length is refused as not applied, before anything is sent', async () => {
    const host = hostFiles({ reads: { total: 10 } });
    const adapter = moduleOver({ base: vendor.graph, files: host.files, logged: logging() });
    const outcome = await adapter.createRecord(reply({ Body: 'the deck', File: stored(undefined) })).catch((error: unknown) => error);
    expect(outcome).toBeInstanceOf(Error);
    expect(outcome instanceof Error ? outcome.message : '').toContain('carries no length');
    expect(outcome instanceof Error ? outcome.name : '').toBe('WriteNotAppliedError');
    expect(vendor.requests).toEqual([]);
    expect(host.opened).toEqual([]);
  });
});

describe('the upload as the kit sends it', () => {
  const png = (source: RequestBodySource) => ({ source, length: 3, filename: 'a.png', mimeType: 'image/png' });

  function seenOver(): { fetchImpl: typeof fetch; inits: Array<RequestInit | undefined>; urls: string[] } {
    const inits: Array<RequestInit | undefined> = [];
    const urls: string[] = [];
    const fetchImpl: typeof fetch = async (input, init) => {
      urls.push(String(input));
      inits.push(init);
      if (urls.length === 1) return new Response('{}', { status: 429, headers: { 'retry-after': '0' } });
      return new Response(JSON.stringify({ id: 'MEDIA-UP' }));
    };
    return { fetchImpl, inits, urls };
  }

  it('hands fetch a function that opens the file, with the form declaring its length', async () => {
    const { fetchImpl, inits } = seenOver();
    await whatsappNumbers({ accessToken: TOKEN, phoneNumberId: PHONE, graphBaseUrl: 'http://graph.test/v19.0', fetch: fetchImpl, log: logging().log })().uploadMedia({
      source: () => asyncOf([new Uint8Array([1, 2, 3])]),
      length: 3,
      filename: 'a.png',
      mimeType: 'image/png',
    });
    expect(typeof inits[0]?.body).toBe('function');
    expect(JSON.stringify(inits[0]?.headers)).toContain('content-length');
  });

  it('a body that can be read once is refused by the kit, after the first send, and is not sent again', async () => {
    const { fetchImpl, urls } = seenOver();
    const once = asyncOf([new Uint8Array([1, 2, 3])]);
    const outcome = await whatsappNumbers({ accessToken: TOKEN, phoneNumberId: PHONE, graphBaseUrl: 'http://graph.test/v19.0', fetch: fetchImpl, log: logging().log })()
      .uploadMedia(png(once))
      .catch((error: unknown) => error);
    expect(textsOf(outcome).join('\n')).toContain('the request body can be read only once, so it could not be sent again');
    expect(urls).toHaveLength(1);
  });
});

/** A fetch that answers the lookup with a link and a size, and the link with what the case scripts, counting the link requests. */
function scriptedMeta(linkAnswer: () => Response | Error, options: { size?: number; link?: string } = {}): { fetchImpl: typeof fetch; linkRequests: string[] } {
  const linkRequests: string[] = [];
  const link = options.link ?? `http://graph.test/lookaside/MEDIA-1?sig=${SIGNATURE}`;
  const fetchImpl: typeof fetch = async (input) => {
    const url = String(input);
    if (url === 'http://graph.test/v19.0/MEDIA-1') return new Response(JSON.stringify({ url: link, file_size: options.size ?? 600 }));
    linkRequests.push(url);
    const next = linkAnswer();
    if (next instanceof Error) throw next;
    return next;
  };
  return { fetchImpl, linkRequests };
}

/** A body that sends `before` bytes and then fails with a text that quotes the link and the token, as a cut connection's does. */
function cutBody(before: number, quoting: string): Response {
  let sent = 0;
  return new Response(
    new ReadableStream<Uint8Array>({
      pull(controller) {
        if (sent >= before) {
          controller.error(new Error(`terminated: read ECONNRESET while fetching ${quoting} with ${TOKEN}`, { cause: Object.assign(new Error(`socket of ${quoting} closed`), { code: 'ECONNRESET' }) }));
          return;
        }
        controller.enqueue(Uint8Array.from({ length: Math.min(1_000, before - sent) }, () => 7));
        sent += 1_000;
      },
    }),
    { headers: { 'content-length': '600' } },
  );
}

describe('a download that fails never says the token or the link', () => {
  const LINK = `http://graph.test/lookaside/MEDIA-1?sig=${SIGNATURE}`;

  it('after a 404 for the media says which media and the status', async () => {
    const { fetchImpl } = scriptedMeta(() => new Response('{"error":{"message":"gone"}}', { status: 404 }));
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    const message = outcome.error instanceof Error ? outcome.error.message : '';
    expect(message).toContain('MEDIA-1');
    expect(message).toContain('404');
    expect(message).toContain('graph.test');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it.each([
    ['the lookup', true],
    ['the link', false],
  ])('after a 401 from %s says Meta refused the access token and names the credential to reconnect, and is asked once', async (_name, onLookup) => {
    const urls: string[] = [];
    const fetchImpl: typeof fetch = async (input) => {
      urls.push(String(input));
      if (onLookup || urls.length > 1) return new Response('{}', { status: 401 });
      return new Response(JSON.stringify({ url: LINK, file_size: 600 }));
    };
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('Meta refused the access token: reconnect the @lf/whatsapp credential');
    expect(urls).toHaveLength(onLookup ? 1 : 2);
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('after a 500 that stays after the retries, names the media and the host and no link', async () => {
    jest.useFakeTimers();
    const { fetchImpl, linkRequests } = scriptedMeta(() => new Response('oops', { status: 500 }));
    const host = hostFiles();
    const logged = logging();
    const pending = downloadedAndStored(moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    await jest.advanceTimersByTimeAsync(120_000);
    const outcome = await pending;
    expect(outcome.error instanceof Error ? outcome.error.message : '').toMatch(/^whatsapp: Meta media MEDIA-1 could not be fetched — .*HTTP 500 after 4 attempts/);
    expect(linkRequests.length).toBeGreaterThan(1);
    expect(logged.lines.length).toBeGreaterThan(0);
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('after a connection that never came, names no link', async () => {
    jest.useFakeTimers();
    const refused = () => Object.assign(new Error(`connect to ${LINK} with ${TOKEN} refused`), { cause: Object.assign(new Error(`connect ECONNREFUSED ${LINK}`), { code: 'ECONNREFUSED' }) });
    const { fetchImpl } = scriptedMeta(refused);
    const host = hostFiles();
    const logged = logging();
    const pending = downloadedAndStored(moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    await jest.advanceTimersByTimeAsync(120_000);
    const outcome = await pending;
    expect(outcome.error).toBeInstanceOf(Error);
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('after a connection cut in the middle of the body, fails the host\'s store by name with no link in any cause', async () => {
    const { fetchImpl } = scriptedMeta(() => cutBody(300, LINK));
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    expect(outcome.error).toBeInstanceOf(Error);
    expect(host.stored.size).toBe(0);
    expect(textsOf(outcome.error).join('\n')).toContain('ECONNRESET');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('after a body shorter than Meta described, fails by name and stores nothing', async () => {
    const { fetchImpl } = scriptedMeta(() => new Response(Uint8Array.from({ length: 400 }, () => 1)), { size: 600 });
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    expect(textsOf(outcome.error).join('\n')).toContain('was declared to be 600 bytes, but 400 arrived');
    expect(host.stored.size).toBe(0);
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('after a request the host refuses, whose text holds the whole link, names the host and keeps the refusal a refusal', async () => {
    const refusal = () => Object.assign(new Error(`listen-fire refused this request: ${LINK} is not a host this module may reach`), { code: POLICY_REFUSAL_CODE });
    const { fetchImpl } = scriptedMeta(refusal);
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    expect(outcome.error).toBeInstanceOf(Error);
    expect(Reflect.get(outcome.error instanceof Error ? outcome.error : {}, 'code')).toBe(POLICY_REFUSAL_CODE);
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('graph.test');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('after the lookup is refused with the token in its text, names no token', async () => {
    const fetchImpl: typeof fetch = async () => {
      throw Object.assign(new Error(`could not send Authorization: Bearer ${TOKEN}`), { code: 'EPIPE' });
    };
    const host = hostFiles();
    const logged = logging();
    jest.useFakeTimers();
    const pending = downloadedAndStored(moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged, fetchImpl }), host, 'MEDIA-1');
    await jest.advanceTimersByTimeAsync(120_000);
    const outcome = await pending;
    expect(outcome.error).toBeInstanceOf(Error);
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });
});

describe('what a failure keeps', () => {
  const link = new URL(`https://lookaside.example/media/MEDIA-1?sig=${SIGNATURE}`);
  const forms = [
    link.href,
    encodeURIComponent(link.href),
    encodeURI(link.href),
    link.href.split('/').join('\\/'),
    `/media/MEDIA-1?sig=${SIGNATURE}`,
    TOKEN,
    encodeURIComponent(TOKEN),
    encodeURIComponent(encodeURIComponent(link.href)),
  ];

  it('masks the details a spent retry carries, deeply, and the link and token in every written form', () => {
    const details = { status: 500, attempts: 3, waitedMs: 70, cause: new Error(`cut at ${forms[0]}`), also: { nested: [forms[1], { deeper: forms[5] }], list: forms.slice(2) } };
    const error = new RetriesExhaustedError(`gave up on ${forms[3]} with ${forms[6]}`, details);
    const masked = maskedError(error, maskerFor({ token: TOKEN, links: [link] }));
    expect(masked).toBeInstanceOf(RetriesExhaustedError);
    const texts = textsOf(masked);
    const everything = [...texts, JSON.stringify(masked instanceof RetriesExhaustedError ? masked.details : null)].join('\n');
    for (const form of forms) expect(everything).not.toContain(form);
    expect(everything).not.toContain(SIGNATURE);
    expect(everything).not.toContain('sig=');
    expect(masked instanceof RetriesExhaustedError ? [masked.status, masked.attempts] : []).toEqual([500, 3]);
  });
});

describe('Twilio media', () => {
  const handle = 'https://api.twilio.com/2010-04-01/Accounts/AC1/Messages/MM1/Media/ME1';
  const twilio = (id: string): FileRef => ({ __brand: 'FileRef', name: id, source: ownedFileSource({ adapterType: 'whatsapp', handle }) });

  it('is fetched with no credential, its redirect followed once with none, and answered as a body with the length the CDN states', async () => {
    const requests: Array<{ url: string; authorization: string | null; redirect: string | undefined }> = [];
    const fetchImpl: typeof fetch = async (input, init) => {
      requests.push({ url: String(input), authorization: new Headers(init?.headers).get('authorization'), redirect: init?.redirect });
      if (requests.length === 1) return new Response(null, { status: 307, headers: { location: 'https://media.twilio-cdn.test/ME1' } });
      return new Response('twilio bytes', { headers: { 'content-type': 'image/png', 'content-length': '12' } });
    };
    const host = hostFiles();
    const adapter = moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged: logging(), fetchImpl });
    const answer = await adapter.resolveFileRef?.({ ref: twilio('ME1') });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');
    await host.files.put(answer.source, { name: 'ME1', contentType: 'image/png', ...(answer.size === undefined ? {} : { size: answer.size }) });
    expect(answer.size).toBe(12);
    expect(requests).toEqual([
      { url: handle, authorization: null, redirect: 'manual' },
      { url: 'https://media.twilio-cdn.test/ME1', authorization: null, redirect: 'manual' },
    ]);
    expect(new TextDecoder().decode(host.stored.get('stored-0')?.[0])).toBe('twilio bytes');
  });

  it('answered with a 401 says that Twilio asks for a login this module does not hold, and names no address', async () => {
    const fetchImpl: typeof fetch = async () => new Response('{"message":"Authenticate"}', { status: 401 });
    const host = hostFiles();
    const logged = logging();
    const outcome = { error: await moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged, fetchImpl }).resolveFileRef?.({ ref: twilio('ME1') }).catch((error: unknown) => error) };
    const message = outcome.error instanceof Error ? outcome.error.message : '';
    expect(message).toContain('api.twilio.com answered 401: it asks for a login, and this module holds none for media');
    expect(message).not.toContain('Accounts/AC1');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('is not followed through a second redirect, and the failure names the host and no address', async () => {
    const fetchImpl: typeof fetch = async () => new Response(null, { status: 307, headers: { location: 'https://media.twilio-cdn.test/ME1?sig=SECRET-SIGNATURE-123' } });
    const host = hostFiles();
    const logged = logging();
    const outcome = { error: await moduleOver({ base: 'http://graph.test/v19.0', files: host.files, logged, fetchImpl }).resolveFileRef?.({ ref: twilio('ME1') }).catch((error: unknown) => error) };
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('media.twilio-cdn.test answered 307, a second redirect this module does not follow');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });
});

describe('the module', () => {
  it('declares resolveFileRef and the files capability, and a component that reaches the hosts it names', () => {
    const adapter = moduleOver({ base: 'http://graph.test/v19.0', files: refusingStreams('no files'), logged: logging() });
    expect(typeof adapter.resolveFileRef).toBe('function');
    const manifest = loadedWhatsapp(whatsappModule, {
      tenant: 'team-1',
      credential: { name: 'whatsapp', fields: async () => ({ accessToken: TOKEN, phoneNumberId: PHONE }), update: async () => {} },
      log: logging().log,
      files: refusingStreams('no files'),
      kv: { get: async () => undefined, set: async () => {}, delete: async () => {}, list: async () => [], compareAndSet: async () => false },
    }).manifest;
    expect(manifest.methods).toContain('resolveFileRef');
    expect(packageJson.lf.capabilities).toEqual(['files']);
    expect(packageJson.lf.component).toBe('dist/whatsapp.wasm');
    // The host Meta serves its media links from is not known from this repository, so none is declared.
    expect(packageJson.lf.reaches).toEqual(['graph.facebook.com', 'api.twilio.com']);
  });

  const sources = readdirSync(join(__dirname, '..')).filter((name) => name.endsWith('.ts') && !name.endsWith('.d.ts'));

  it.each(sources)('%s collects no file body and imports no Node stream, Blob or form', (name) => {
    const text = readFileSync(join(__dirname, '..', name), 'utf8');
    // A small JSON answer is read with `.json()` and is no file body; every other way to read a whole body is a pattern here.
    expect(text).not.toMatch(/\.text\(|\.blob\(|\.bytes\(|\.arrayBuffer\(|\.getReader\(|arrayBuffer\(|Buffer\.concat|collect\(|node:stream|new FormData|new Blob|\bBuffer\b/);
  });
});
