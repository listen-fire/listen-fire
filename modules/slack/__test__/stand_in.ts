// What the file tests stand in for: Slack on loopback (the Web API, a private
// file link, an upload address), the host's files kept by SHA-256, and the
// texts a failure holds. Slack's own answers are scripted only where a case
// needs a fault; the rest is what Slack documents for these methods.

import { createHash } from 'node:crypto';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';

import type { FileRef } from 'engine-contracts';
import type { FileBytes, ModuleFileStreams, PutFileInput } from 'module-kit/define';
import { ownedFileSource } from 'movement-engine/public/adapter';

import { slackModule } from '../index';
import { loadedSlack, sendingFetch } from './loaded';

export const TOKEN = 'xoxb-SECRET-slack-token';
export const LINK_SECRET = 'LINKSECRET-abc123';
export const UPLOAD_SECRET = 'UPSECRET-xyz789';
const CHUNK = 65_536;

/** Byte i of a test file: a repeating pattern that no shorter or reordered copy matches. */
export function* pattern(total: number): Generator<Uint8Array> {
  for (let at = 0; at < total; at += CHUNK) {
    yield Uint8Array.from({ length: Math.min(CHUNK, total - at) }, (_, i) => ((at + i) * 7 + Math.floor((at + i) / 251)) % 256);
  }
}

export function sha256Of(chunks: Iterable<Uint8Array>): string {
  const hash = createHash('sha256');
  for (const chunk of chunks) hash.update(chunk);
  return hash.digest('hex');
}

export interface HeldFile {
  name: string;
  mimetype: string;
  /** The size `files.info` states. */
  size: number;
  /** How many bytes the link serves (and declares); the size unless the case says otherwise. */
  total: number;
  /** `html`: the link answers a sign in page with status 200. `cut`: the link declares `total` and drops the connection halfway. */
  mode?: 'html' | 'cut';
}

export interface Seen {
  method: string;
  url: string;
  authorization: string | undefined;
}

export interface Upload {
  url: string;
  authorization: string | undefined;
  contentType: string | undefined;
  contentLength: string | undefined;
  received: number;
  sha256: string;
}

export interface Slack {
  /** The Web API base URL the module is given. */
  api: string;
  files: Map<string, HeldFile>;
  requests: Seen[];
  uploads: Upload[];
  /** The forms `files.getUploadURLExternal` and `files.completeUploadExternal` took. */
  uploadRequests: Record<string, string>[];
  completions: Record<string, string>[];
  /** An upload answers 429 this many times before it is accepted. */
  slowDownUploads: number;
  /** When set, every upload answers this status with a body that quotes the request, as a failing server's page may. */
  uploadStatus?: number;
  /** When set, `files.completeUploadExternal` answers this status. */
  completeStatus?: number;
  /** When set, every request for the private link answers this status with a body that quotes the request. */
  linkStatus?: number;
  stop(): Promise<void>;
}

export async function slackStandIn(): Promise<Slack> {
  const state: Slack = { api: '', files: new Map(), requests: [], uploads: [], uploadRequests: [], completions: [], slowDownUploads: 0, stop: async () => undefined };
  let origin = '';
  const handle = async (request: IncomingMessage, response: ServerResponse) => {
    const url = request.url ?? '';
    const authorization = request.headers.authorization;
    state.requests.push({ method: request.method ?? '', url, authorization });
    const json = (status: number, value: unknown) => response.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(value));
    const quoting = () => `${request.method} ${origin}${url} authorization=${authorization ?? 'none'}`;
    if (request.method === 'GET' && url.startsWith('/files-pri/')) {
      const id = /^\/files-pri\/T1-([^/]+)\//.exec(url)?.[1] ?? '';
      const held = state.files.get(id);
      if (state.linkStatus !== undefined) return void response.writeHead(state.linkStatus, { 'content-type': 'text/plain' }).end(quoting());
      if (authorization !== `Bearer ${TOKEN}` || held === undefined) return void response.writeHead(200, { 'content-type': 'text/html' }).end('<html>Sign in to Slack</html>');
      if (held.mode === 'html') return void response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' }).end('<html>Sign in to Slack</html>');
      response.writeHead(200, { 'content-type': held.mimetype, 'content-length': String(held.total) });
      let sent = 0;
      for (const chunk of pattern(held.total)) {
        if (held.mode === 'cut' && sent >= held.total / 2) return void response.destroy();
        sent += chunk.length;
        if (!response.write(chunk)) await new Promise((drained) => response.once('drain', drained));
      }
      return void response.end();
    }
    const chunks: Buffer[] = [];
    let received = 0;
    const hash = createHash('sha256');
    for await (const chunk of request) {
      const buffer = Buffer.from(chunk);
      received += buffer.length;
      hash.update(buffer);
      chunks.push(buffer);
    }
    if (request.method === 'POST' && url.startsWith('/upload/')) {
      if (state.uploadStatus !== undefined) return void response.writeHead(state.uploadStatus, { 'content-type': 'text/plain' }).end(quoting());
      if (state.slowDownUploads > 0) {
        state.slowDownUploads -= 1;
        return void response.writeHead(429, { 'retry-after': '1' }).end();
      }
      state.uploads.push({ url, authorization, contentType: request.headers['content-type'], contentLength: request.headers['content-length'], received, sha256: hash.digest('hex') });
      return void response.writeHead(200, { 'content-type': 'text/plain' }).end(`OK - ${received}`);
    }
    const form = Object.fromEntries(new URLSearchParams(Buffer.concat(chunks).toString('utf8')));
    const method = url.replace(/^\/api\//, '');
    if (authorization !== `Bearer ${TOKEN}`) return void json(200, { ok: false, error: 'invalid_auth' });
    if (method === 'files.info') {
      const id = form['file'] ?? '';
      const held = state.files.get(id);
      if (held === undefined) return void json(200, { ok: false, error: 'file_not_found' });
      const link = `${origin}/files-pri/T1-${id}/${held.name}?t=${LINK_SECRET}`;
      return void json(200, { ok: true, file: { id, name: held.name, mimetype: held.mimetype, size: held.size, url_private: link, url_private_download: link } });
    }
    if (method === 'conversations.info') return void json(200, { ok: true, channel: { id: form['channel'], is_member: true } });
    if (method === 'files.getUploadURLExternal') {
      state.uploadRequests.push(form);
      return void json(200, { ok: true, upload_url: `${origin}/upload/v1/${UPLOAD_SECRET}`, file_id: `FUP${state.uploadRequests.length}` });
    }
    if (method === 'files.completeUploadExternal') {
      state.completions.push(form);
      if (state.completeStatus !== undefined) return void response.writeHead(state.completeStatus).end();
      return void json(200, { ok: true });
    }
    return void json(200, { ok: true });
  };
  const server: Server = createServer((request, response) => void handle(request, response));
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the stand-in did not listen on a port');
  origin = `http://127.0.0.1:${address.port}`;
  state.api = `${origin}/api/`;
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

export interface HostFiles {
  files: ModuleFileStreams;
  stored: Map<string, Uint8Array[]>;
  putSources: FileBytes[];
  opened: FileRef[];
}

/** The host's files, kept by chunks: what a put was handed, and what a read of a stored file gives. A put whose bytes are not the declared size fails by name, as the host's does. */
export function hostFiles(options: { reads?: { total: number } } = {}): HostFiles {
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

export interface Logged {
  lines: string[];
  log: { debug(line: string): void; info(line: string): void; warn(line: string): void; error(line: string): void };
}

export function logging(): Logged {
  const lines: string[] = [];
  const keep = (line: string, extra?: unknown) => void lines.push(extra === undefined ? line : `${line} ${JSON.stringify(extra)}`);
  return { lines, log: { debug: keep, info: keep, warn: keep, error: keep } };
}

export function moduleOver(options: { base: string; files: ModuleFileStreams; logged: Logged; fetchImpl?: typeof fetch }) {
  return loadedSlack(slackModule, {
    tenant: 'team-1',
    credential: { name: 'slack', fields: async () => ({ accessToken: TOKEN }), update: async () => {} },
    fetch: options.fetchImpl ?? sendingFetch,
    log: options.logged.log,
    files: options.files,
    kv: { get: async () => undefined, set: async () => {}, delete: async () => {}, list: async () => [], compareAndSet: async () => false },
    baseUrlOverride: options.base,
  }).adapter;
}

export type Adapter = ReturnType<typeof moduleOver>;

export const slackFile = (id: string, extra: Partial<FileRef> = {}): FileRef => ({ __brand: 'FileRef', name: `${id}.pdf`, source: ownedFileSource({ adapterType: 'slack', handle: id }), ...extra });

/** Every text an outcome holds: each message, name, stack and own property down the causes. */
export function textsOf(outcome: unknown): string[] {
  const texts: string[] = [];
  for (let e: unknown = outcome, depth = 0; depth < 8; depth++) {
    if (!(e instanceof Error)) {
      if (e !== undefined && depth > 0) texts.push(JSON.stringify(e) ?? String(e));
      break;
    }
    texts.push(`${e.name}: ${e.message}`, e.stack ?? '');
    for (const key of Object.getOwnPropertyNames(e)) if (key !== 'cause') texts.push(JSON.stringify(Reflect.get(e, key)) ?? '');
    e = e.cause;
  }
  return texts;
}

export function expectNoSecrets(texts: string[]): void {
  for (const text of texts) {
    expect(text).not.toContain(TOKEN);
    expect(text).not.toContain('SECRET-slack-token');
    expect(text).not.toContain(LINK_SECRET);
    expect(text).not.toContain(UPLOAD_SECRET);
    expect(text).not.toContain('?t=');
    expect(text).not.toContain('/files-pri/');
    expect(text).not.toContain('/upload/v1/');
  }
}
