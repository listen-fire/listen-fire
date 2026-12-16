// A file's bytes move through the host as a stream: the module answers a download with Telegram's response body and the
// size Telegram states, and the kit stores it. Telegram's file URL holds the bot token, so no text a failed download
// produces (an error, its causes, its stack, a log line, the answer) may hold it. The success tests run the module over a
// Telegram stand-in on loopback and a stand-in for the host's files that keeps what it was given by its SHA-256; the
// failure tests give the module a scripted fetch, so a retry costs no time.

import { createHash } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { join } from 'node:path';

import type { FileRef } from 'engine-contracts';
import type { FileBytes, ModuleFileStreams, PutFileInput } from 'module-kit/define';
import { lentContext } from 'module-kit/in_process';

import { telegramModule } from '../index';

jest.setTimeout(60_000);
afterEach(() => jest.useRealTimers());

const TOKEN = '123456:SECRET-bot_token';
// Telegram lets a bot download a file of up to 20 MB.
const TWENTY_MB = 20_000_000;
const CHUNK = 65_536;

/** Byte i of a test file: a repeating pattern that no shorter or reordered copy matches. */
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

interface Seen {
  method: string;
  url: string;
}

interface Vendor {
  base: string;
  /** What Telegram states in getFile for each file id, and the bytes it holds. */
  files: Map<string, { path: string; size: number; total: number }>;
  requests: Seen[];
  stop(): Promise<void>;
}

async function vendor(): Promise<Vendor> {
  const state: Vendor = { base: '', files: new Map(), requests: [], stop: async () => undefined };
  const handle = async (request: IncomingMessage, response: ServerResponse) => {
    state.requests.push({ method: request.method ?? '', url: request.url ?? '' });
    if (request.method === 'POST' && request.url === `/bot${TOKEN}/getFile`) {
      let text = '';
      for await (const chunk of request) text += String(chunk);
      const wanted: unknown = JSON.parse(text);
      const id = typeof wanted === 'object' && wanted !== null ? String(Reflect.get(wanted, 'file_id')) : '';
      const held = state.files.get(id);
      if (held === undefined) {
        response.writeHead(400, { 'content-type': 'application/json' }).end(JSON.stringify({ ok: false, error_code: 400, description: 'Bad Request: wrong file_id' }));
        return;
      }
      response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ ok: true, result: { file_id: id, file_unique_id: `${id}-u`, file_size: held.size, file_path: held.path } }));
      return;
    }
    const prefix = `/file/bot${TOKEN}/`;
    if (request.method === 'GET' && request.url?.startsWith(prefix) === true) {
      const path = request.url.slice(prefix.length);
      const held = [...state.files.values()].find((file) => file.path === path);
      if (held === undefined) {
        response.writeHead(404).end();
        return;
      }
      response.writeHead(200, { 'content-type': 'application/pdf', 'content-length': String(held.total) });
      for (const chunk of pattern(held.total)) if (!response.write(chunk)) await new Promise((drained) => response.once('drain', drained));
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

async function* streamChunks(stream: ReadableStream<Uint8Array>): AsyncGenerator<Uint8Array> {
  const reader = stream.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    yield value;
  }
}

/** The host's files, kept by SHA-256 and chunk count: what a put was handed. A put whose bytes are not the declared size fails by name, as the host's does. */
function hostFiles(): { files: ModuleFileStreams; stored: Map<string, Uint8Array[]>; putSources: FileBytes[] } {
  const stored = new Map<string, Uint8Array[]>();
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
    async *read(): AsyncGenerator<Uint8Array> {
      throw new Error('this module reads no stored file');
    },
  };
  return { files, stored, putSources };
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

function moduleOver(options: { base: string; files: ModuleFileStreams; logged: Logged; fetchImpl?: typeof fetch }) {
  return telegramModule.create(
    lentContext({
      tenant: 'team-1',
      credential: { name: 'telegram', fields: async () => ({ botToken: TOKEN }), update: async () => {} },
      ...(options.fetchImpl === undefined ? {} : { fetch: options.fetchImpl }),
      log: options.logged.log,
      files: options.files,
      kv: { get: async () => undefined, set: async () => {}, delete: async () => {}, list: async () => [], compareAndSet: async () => false },
      baseUrlOverride: options.base,
      validateResults: false,
    }),
  );
}

const attachment = (fileId: string): FileRef => ({ __brand: 'FileRef', name: 'report.pdf', source: { adapterType: 'telegram', handle: fileId } });

/** Every text an outcome holds: each message, name, stack and own property down the causes. */
function textsOf(outcome: unknown): string[] {
  const texts: string[] = [];
  for (let e: unknown = outcome, depth = 0; e instanceof Error && depth < 8; e = e.cause, depth++) {
    texts.push(`${e.name}: ${e.message}`, e.stack ?? '');
    for (const key of Object.getOwnPropertyNames(e)) if (key !== 'cause') texts.push(JSON.stringify(Reflect.get(e, key)) ?? '');
  }
  return texts;
}

function expectNoToken(texts: string[]): void {
  for (const text of texts) {
    expect(text).not.toContain(TOKEN);
    expect(text).not.toContain(encodeURIComponent(TOKEN));
    expect(text).not.toContain('SECRET-bot_token');
  }
}

/** Runs what the module does with the file to its end: the answer, then the host storing it. */
async function downloadedAndStored(adapter: ReturnType<typeof moduleOver>, host: ReturnType<typeof hostFiles>, fileId: string): Promise<{ answer?: Awaited<ReturnType<NonNullable<ReturnType<typeof moduleOver>['resolveFileRef']>>>; error?: unknown }> {
  try {
    const answer = await adapter.resolveFileRef?.({ ref: attachment(fileId) });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');
    await host.files.put(answer.source, { name: 'report.pdf', contentType: answer.contentType ?? 'application/octet-stream', ...(answer.size === undefined ? {} : { size: answer.size }) });
    return { answer };
  } catch (error) {
    return { error };
  }
}

let telegram: Vendor;
beforeEach(async () => {
  telegram = await vendor();
});
afterEach(async () => telegram.stop());

describe('a download', () => {
  it.each([
    ['a small file', 1_234],
    ['a file near the limit for bots, 20 MB', TWENTY_MB],
  ])('of %s is handed to the host as a stream with Telegram\'s stated size, and the host stores the same bytes', async (_name, total) => {
    telegram.files.set('F1', { path: 'documents/file_1.pdf', size: total, total });
    const host = hostFiles();
    const adapter = moduleOver({ base: telegram.base, files: host.files, logged: logging() });

    const answer = await adapter.resolveFileRef?.({ ref: attachment('F1') });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');
    expect(answer.size).toBe(total);
    expect(answer.contentType).toBe('application/pdf');
    // The answer holds the body to store and the file's facts, and no link for the host to fetch.
    expect(Object.keys(answer).sort()).toEqual(['contentType', 'size', 'source']);
    expectNoToken([JSON.stringify({ ...answer, source: undefined })]);

    // What the kit does with the answer: it stores the source through the host's put.
    const stored = await host.files.put(answer.source, { name: 'report.pdf', contentType: 'application/pdf', ...(answer.size === undefined ? {} : { size: answer.size }) });
    expect(host.putSources[0]).toBe(answer.source);
    expect(sha256Of(host.stored.get(stored.source !== undefined && 'handle' in stored.source ? stored.source.handle : '') ?? [])).toBe(sha256Of(pattern(total)));
  });

  it('asks Telegram for the file, then fetches its path once', async () => {
    telegram.files.set('F1', { path: 'documents/file_1.pdf', size: 10, total: 10 });
    const host = hostFiles();
    const adapter = moduleOver({ base: telegram.base, files: host.files, logged: logging() });
    await downloadedAndStored(adapter, host, 'F1');
    expect(telegram.requests.map((request) => `${request.method} ${request.url.replace(TOKEN, '<token>')}`)).toEqual(['POST /bot<token>/getFile', 'GET /file/bot<token>/documents/file_1.pdf']);
  });

  it('a file whose stated size is not its length fails by name when the host stores it', async () => {
    telegram.files.set('F1', { path: 'documents/file_1.pdf', size: 1_000, total: 600 });
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: telegram.base, files: host.files, logged }), host, 'F1');
    expect(outcome.error).toBeInstanceOf(Error);
    expect(textsOf(outcome.error).join('\n')).toContain('was declared to be 1000 bytes, but 600 arrived');
    expect(host.stored.size).toBe(0);
    expectNoToken([...textsOf(outcome.error), ...logged.lines]);
  });
});

/** A fetch that answers getFile with a path and the file's path with what the case scripts, counting the file requests. */
function scriptedTelegram(fileAnswer: () => Response | Error, options: { size?: number } = {}): { fetchImpl: typeof fetch; fileRequests: string[] } {
  const fileRequests: string[] = [];
  const fetchImpl: typeof fetch = async (input) => {
    const url = String(input);
    if (url.endsWith('/getFile')) return new Response(JSON.stringify({ ok: true, result: { file_id: 'F1', file_unique_id: 'U', file_size: options.size ?? 600, file_path: 'documents/file_1.pdf' } }));
    fileRequests.push(url);
    const next = fileAnswer();
    if (next instanceof Error) throw next;
    return next;
  };
  return { fetchImpl, fileRequests };
}

/** A body that sends `before` bytes and then fails with a text that quotes the URL it came from, as a cut connection's does. */
function cutBody(before: number, quoting: string): Response {
  let sent = 0;
  return new Response(
    new ReadableStream<Uint8Array>({
      pull(controller) {
        if (sent >= before) {
          controller.error(new Error(`terminated: read ECONNRESET while fetching ${quoting}`, { cause: Object.assign(new Error(`socket of ${quoting} closed`), { code: 'ECONNRESET' }) }));
          return;
        }
        controller.enqueue(Uint8Array.from({ length: Math.min(1_000, before - sent) }, () => 7));
        sent += 1_000;
      },
    }),
    { headers: { 'content-length': '600' } },
  );
}

describe('a download that fails never says the bot token', () => {
  it('after a 404 for the file says which file and the status', async () => {
    const { fetchImpl, fileRequests } = scriptedTelegram(() => new Response('{"ok":false,"error_code":404,"description":"Not Found"}', { status: 404 }));
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'http://bot.test', files: host.files, logged, fetchImpl }), host, 'F1');
    expect(outcome.error).toBeInstanceOf(Error);
    const message = outcome.error instanceof Error ? outcome.error.message : '';
    expect(message).toContain('"F1"');
    expect(message).toContain('404');
    expect(fileRequests).toHaveLength(1);
    expectNoToken([...textsOf(outcome.error), ...logged.lines]);
  });

  it('after a 500 that stays after the retries, names the file and no URL', async () => {
    jest.useFakeTimers();
    const { fetchImpl, fileRequests } = scriptedTelegram(() => new Response('oops', { status: 500 }));
    const host = hostFiles();
    const logged = logging();
    const pending = downloadedAndStored(moduleOver({ base: 'http://bot.test', files: host.files, logged, fetchImpl }), host, 'F1');
    await jest.advanceTimersByTimeAsync(120_000);
    const outcome = await pending;
    expect(outcome.error).toBeInstanceOf(Error);
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('"F1"');
    expect(fileRequests.length).toBeGreaterThan(1);
    expect(logged.lines.length).toBeGreaterThan(0);
    expectNoToken([...textsOf(outcome.error), ...logged.lines]);
  });

  it('after a connection that never came, names the file and no URL', async () => {
    jest.useFakeTimers();
    const refused = () => Object.assign(new Error(`connect to http://bot.test/file/bot${TOKEN}/documents/file_1.pdf refused`), { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) });
    const { fetchImpl } = scriptedTelegram(refused);
    const host = hostFiles();
    const logged = logging();
    const pending = downloadedAndStored(moduleOver({ base: 'http://bot.test', files: host.files, logged, fetchImpl }), host, 'F1');
    await jest.advanceTimersByTimeAsync(120_000);
    const outcome = await pending;
    expect(outcome.error).toBeInstanceOf(Error);
    expectNoToken([...textsOf(outcome.error), ...logged.lines]);
  });

  it('after a connection cut in the middle of the body, fails the host\'s store with a text that quotes no token', async () => {
    const quoting = `http://bot.test/file/bot${TOKEN}/documents/file_1.pdf`;
    const { fetchImpl } = scriptedTelegram(() => cutBody(300, quoting));
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'http://bot.test', files: host.files, logged, fetchImpl }), host, 'F1');
    expect(outcome.error).toBeInstanceOf(Error);
    expect(host.stored.size).toBe(0);
    expect(textsOf(outcome.error).join('\n')).toContain('ECONNRESET');
    expectNoToken([...textsOf(outcome.error), ...logged.lines]);
  });

  it('after a body shorter than Telegram stated, fails by name and stores nothing', async () => {
    const { fetchImpl } = scriptedTelegram(() => new Response(Uint8Array.from({ length: 400 }, () => 1)), { size: 600 });
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'http://bot.test', files: host.files, logged, fetchImpl }), host, 'F1');
    expect(textsOf(outcome.error).join('\n')).toContain('was declared to be 600 bytes, but 400 arrived');
    expect(host.stored.size).toBe(0);
    expectNoToken([...textsOf(outcome.error), ...logged.lines]);
  });

  it('when Telegram gives the file no path, names the file', async () => {
    const fetchImpl: typeof fetch = async () => new Response(JSON.stringify({ ok: true, result: { file_id: 'F1', file_unique_id: 'U' } }));
    const host = hostFiles();
    const outcome = await downloadedAndStored(moduleOver({ base: 'http://bot.test', files: host.files, logged: logging(), fetchImpl }), host, 'F1');
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('"F1" has no file_path');
  });
});

describe('the module collects no file body', () => {
  const sources = readdirSync(join(__dirname, '..')).filter((name) => name.endsWith('.ts') && !name.endsWith('.d.ts'));

  it.each(sources)('%s has no read of a body into one buffer and imports no Node stream', (name) => {
    const text = readFileSync(join(__dirname, '..', name), 'utf8');
    expect(text).not.toMatch(/arrayBuffer\(|Buffer\.concat|collect\(|node:stream|\bReadable\b(?!Stream)/);
  });
});

/**
 * A file with no size anywhere (getFile states none, the file value carries none): the module answers with no size and
 * the kit checks no length, so only the transport can tell a cut body. These record what happens to each way a body
 * can end short, over a real connection on loopback.
 */
describe('a download with no stated size', () => {
  type Ending = 'cut with a stated length' | 'cut while chunked' | 'chunked and ended cleanly';

  async function downloadedFrom(ending: Ending): Promise<{ stored: number[]; error?: unknown; answerSize?: number }> {
    const sent = Uint8Array.from({ length: 300 }, () => 7);
    const server = createServer((request, response) => {
      if (request.method === 'POST') {
        request.resume();
        response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ ok: true, result: { file_id: 'F1', file_unique_id: 'U', file_path: 'documents/file_1.pdf' } }));
        return;
      }
      if (ending === 'cut with a stated length') response.writeHead(200, { 'content-length': '600' });
      else response.writeHead(200);
      response.write(sent, () => {
        if (ending === 'chunked and ended cleanly') response.end();
        else setTimeout(() => request.socket.destroy(), 20);
      });
    });
    await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
    const address = server.address();
    if (address === null || typeof address === 'string') throw new Error('the stand-in did not listen on a port');
    const host = hostFiles();
    try {
      const adapter = moduleOver({ base: `http://127.0.0.1:${address.port}`, files: host.files, logged: logging() });
      const answer = await adapter.resolveFileRef?.({ ref: attachment('F1') });
      if (answer === undefined) throw new Error('the module answers resolveFileRef');
      await host.files.put(answer.source, { name: 'report.pdf', contentType: 'application/pdf', ...(answer.size === undefined ? {} : { size: answer.size }) });
      return { stored: [...host.stored.values()].map((chunks) => chunks.reduce((sum, chunk) => sum + chunk.length, 0)), ...(answer.size === undefined ? {} : { answerSize: answer.size }) };
    } catch (error) {
      return { stored: [...host.stored.values()].map((chunks) => chunks.reduce((sum, chunk) => sum + chunk.length, 0)), error };
    } finally {
      server.closeAllConnections();
      await new Promise<void>((closed) => server.close(() => closed()));
    }
  }

  it('answers with no size', async () => {
    const outcome = await downloadedFrom('chunked and ended cleanly');
    expect(outcome.answerSize).toBeUndefined();
  });

  it.each<[Ending]>([['cut with a stated length'], ['cut while chunked']])('is caught by the transport when the body is %s', async (ending) => {
    const outcome = await downloadedFrom(ending);
    expect(outcome.error).toBeDefined();
    expect(outcome.stored).toEqual([]);
  });

  // Nothing counts the bytes when no size is known, so a body the sender ends cleanly at any length is taken as the whole file.
  it('stores a body that ends cleanly short, as if it were whole', async () => {
    const outcome = await downloadedFrom('chunked and ended cleanly');
    expect(outcome.error).toBeUndefined();
    expect(outcome.stored).toEqual([300]);
  });
});
