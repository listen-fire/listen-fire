// The web platform pieces module code expects and QuickJS (componentize-qjs)
// lacks, built over the component's imports, which are handed in: `globals.ts`
// passes the real ones, a test passes fakes. Only what module-kit and the
// modules built on it use: a request body from bytes, a source or a function
// that opens one, a response body whole or in chunks, no abort signal.

// The imports' declarations come along into any program that loads this
// file, a module's own type check among them. Without `preserve`, the
// published declarations would drop the reference.
/// <reference path="./wasi.ts" preserve="true" />

import type { ByteStreamReader, ErrorCode, Fields, FutureReader, Method, Outcome, Request, Response, TrailersOutcome } from 'wasi:http/types@0.3.0';
import type { FileBytes } from '../define';
import { LIMIT_REACHED_CODE, POLICY_REFUSAL_CODE } from '../retry_fetch';
import { inPieces } from './files';

// ── Text ──────────────────────────────────────────────────────────────────

const REPLACEMENT = 0xfffd;

/** `TextEncoder`: UTF-8 only, as the standard's is. A lone surrogate is
 *  encoded as U+FFFD. */
export class ComponentTextEncoder {
  readonly encoding = 'utf-8';

  encode(input = ''): Uint8Array {
    const bytes: number[] = [];
    for (let at = 0; at < input.length; at++) {
      let point = input.charCodeAt(at);
      if (point >= 0xd800 && point <= 0xdfff) {
        const low = input.charCodeAt(at + 1);
        if (point <= 0xdbff && low >= 0xdc00 && low <= 0xdfff) {
          point = 0x10000 + ((point - 0xd800) << 10) + (low - 0xdc00);
          at++;
        } else {
          point = REPLACEMENT;
        }
      }
      if (point < 0x80) bytes.push(point);
      else if (point < 0x800) bytes.push(0xc0 | (point >> 6), 0x80 | (point & 0x3f));
      else if (point < 0x10000) bytes.push(0xe0 | (point >> 12), 0x80 | ((point >> 6) & 0x3f), 0x80 | (point & 0x3f));
      else bytes.push(0xf0 | (point >> 18), 0x80 | ((point >> 12) & 0x3f), 0x80 | ((point >> 6) & 0x3f), 0x80 | (point & 0x3f));
    }
    return new Uint8Array(bytes);
  }
}

const UTF8_LABELS: ReadonlySet<string> = new Set(['utf-8', 'utf8', 'unicode-1-1-utf-8', 'unicode11utf8', 'unicode20utf8', 'x-unicode20utf8']);

function bytesOf(input: ArrayBuffer | ArrayBufferView | undefined): Uint8Array {
  if (input === undefined) return new Uint8Array(0);
  if (ArrayBuffer.isView(input)) return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
  return new Uint8Array(input);
}

/**
 * `TextDecoder`: UTF-8 only, decoded as the Encoding standard says. Each
 * maximal ill-formed subsequence becomes one U+FFFD (or a `TypeError` when
 * `fatal`), and a leading byte order mark is dropped unless `ignoreBOM`. A
 * whole input at a time: no `stream` option.
 */
export class ComponentTextDecoder {
  readonly encoding = 'utf-8';
  readonly fatal: boolean;
  readonly ignoreBOM: boolean;

  constructor(label = 'utf-8', options: { fatal?: boolean; ignoreBOM?: boolean } = {}) {
    if (!UTF8_LABELS.has(label.trim().toLowerCase())) {
      throw new RangeError(`TextDecoder in a component decodes UTF-8 only, not "${label}"`);
    }
    this.fatal = options.fatal === true;
    this.ignoreBOM = options.ignoreBOM === true;
  }

  decode(input?: ArrayBuffer | ArrayBufferView, options?: { stream?: boolean }): string {
    if (options?.stream === true) throw new TypeError('TextDecoder in a component decodes a whole input at a time (no `stream`)');
    const bytes = bytesOf(input);
    const units: number[] = [];
    let text = '';
    const flush = () => {
      text += String.fromCharCode(...units);
      units.length = 0;
    };
    const malformed = () => {
      if (this.fatal) throw new TypeError('The encoded data was not valid UTF-8');
      units.push(REPLACEMENT);
    };
    let at = bytes.length >= 3 && !this.ignoreBOM && bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf ? 3 : 0;
    while (at < bytes.length) {
      const lead = bytes[at++];
      let needed: number;
      let point: number;
      let lower = 0x80;
      let upper = 0xbf;
      if (lead < 0x80) {
        needed = 0;
        point = lead;
      } else if (lead >= 0xc2 && lead <= 0xdf) {
        needed = 1;
        point = lead & 0x1f;
      } else if (lead >= 0xe0 && lead <= 0xef) {
        needed = 2;
        point = lead & 0x0f;
        if (lead === 0xe0) lower = 0xa0;
        if (lead === 0xed) upper = 0x9f;
      } else if (lead >= 0xf0 && lead <= 0xf4) {
        needed = 3;
        point = lead & 0x07;
        if (lead === 0xf0) lower = 0x90;
        if (lead === 0xf4) upper = 0x8f;
      } else {
        malformed();
        continue;
      }
      let complete = true;
      for (; needed > 0; needed--) {
        const next = bytes[at];
        // A byte that cannot continue the sequence ends it unconsumed: it is
        // read again as the start of what follows.
        if (next === undefined || next < lower || next > upper) {
          complete = false;
          break;
        }
        point = (point << 6) | (next & 0x3f);
        lower = 0x80;
        upper = 0xbf;
        at++;
      }
      if (!complete) {
        malformed();
      } else if (point < 0x10000) {
        units.push(point);
      } else {
        point -= 0x10000;
        units.push(0xd800 + (point >> 10), 0xdc00 + (point & 0x3ff));
      }
      if (units.length >= 8192) flush();
    }
    flush();
    return text;
  }
}

const utf8 = { encoder: new ComponentTextEncoder(), decoder: new ComponentTextDecoder() };

// ── Console ───────────────────────────────────────────────────────────────

export type HostLog = (level: 'debug' | 'info' | 'warn' | 'error', message: string) => void;

function shown(value: unknown): string {
  if (typeof value === 'string') return value;
  if (value instanceof Error) return value.stack ?? `${value.name}: ${value.message}`;
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
}

/** `console`, each line to the host's log at the matching level. Its
 *  arguments are joined by spaces; no format specifiers. */
export function componentConsole(log: HostLog) {
  const at =
    (level: Parameters<HostLog>[0]) =>
    (...values: unknown[]): void =>
      log(level, values.map(shown).join(' '));
  return { debug: at('debug'), trace: at('debug'), log: at('info'), info: at('info'), warn: at('warn'), error: at('error') };
}

// ── Timers ────────────────────────────────────────────────────────────────

/** `wasi:clocks/monotonic-clock`'s `wait-for`: nanoseconds. */
export type WaitFor = (nanoseconds: bigint) => Promise<void> & { cancel?(): void };

/** `setTimeout` and `clearTimeout` over the clock's waits. */
export function componentTimers(waitFor: WaitFor) {
  const pending = new Map<number, { cancel?(): void }>();
  let last = 0;
  return {
    setTimeout<A extends unknown[]>(callback: (...args: A) => void, ms?: number, ...args: A): number {
      const id = ++last;
      const delay = typeof ms === 'number' && ms > 0 ? Math.ceil(ms) : 0;
      const wait = waitFor(BigInt(delay) * 1_000_000n);
      pending.set(id, wait);
      wait.then(
        () => {
          if (pending.delete(id)) callback(...args);
        },
        () => pending.delete(id),
      );
      return id;
    },
    clearTimeout(id: number | undefined): void {
      if (id === undefined) return;
      const wait = pending.get(id);
      if (wait === undefined) return;
      pending.delete(id);
      // Cancels the wait only from the `handle` call that started it; elsewhere
      // the wait runs out unseen, and its callback is not called.
      wait.cancel?.();
    },
  };
}

// ── Fetch ─────────────────────────────────────────────────────────────────

/** componentize-qjs's global `wit`: makers of component-model streams and futures. */
export interface ComponentIntrinsics {
  Stream: {
    (type: number): { readable: ByteStreamReader; writable: { writeAll(bytes: Uint8Array): Promise<number>; drop(): void } };
    U8: number;
  };
  Future: {
    from<T>(value: T | Promise<T>, type: number): { readable: FutureReader<T> };
    // The constants are named after the WIT types: `future<result<option<trailers>, error-code>>`
    // and `future<result<_, error-code>>`.
    RESULT_OPTION_OTHER_ERROR_CODE: number;
    RESULT_VOID_ERROR_CODE: number;
  };
}

/** What `fetch` is built over: the component's `wasi:http` imports and `wit`. */
export interface HttpImports {
  Fields: { fromList(entries: Array<[string, Uint8Array]>): Fields };
  Request: { 'new'(headers: Fields, contents: ByteStreamReader | AsyncIterable<Uint8Array> | undefined, trailers: FutureReader<TrailersOutcome>, options: undefined): [Request, FutureReader<Outcome>] };
  Response: { consumeBody(response: Response, processed: FutureReader<Outcome>): [ByteStreamReader, FutureReader<TrailersOutcome>] };
  send(request: Request): Promise<Response>;
  wit: ComponentIntrinsics;
}

export type HeadersInput = Record<string, string> | Array<[string, string]> | { forEach(each: (value: string, name: string) => void): void };

export function headerEntries(input: HeadersInput | undefined): Array<[string, string]> {
  if (input === undefined) return [];
  if (Array.isArray(input)) return input;
  if (typeof input.forEach === 'function') {
    const entries: Array<[string, string]> = [];
    input.forEach((value: string, name: string) => entries.push([name, value]));
    return entries;
  }
  return Object.entries(input);
}

/** The response's headers: what `Headers` answers, read-only. */
export class ComponentHeaders {
  readonly #values = new Map<string, string>();

  constructor(entries: Array<[string, string]>) {
    for (const [name, value] of entries) {
      const key = name.toLowerCase();
      const earlier = this.#values.get(key);
      this.#values.set(key, earlier === undefined ? value : `${earlier}, ${value}`);
    }
  }

  get(name: string): string | null {
    return this.#values.get(name.toLowerCase()) ?? null;
  }

  has(name: string): boolean {
    return this.#values.has(name.toLowerCase());
  }

  forEach(each: (value: string, name: string) => void): void {
    for (const [name, value] of this.#values) each(value, name);
  }

  entries(): IterableIterator<[string, string]> {
    return this.#values.entries();
  }

  [Symbol.iterator](): IterableIterator<[string, string]> {
    return this.#values.entries();
  }
}

/** What is left of a response body the host is still sending. */
export interface LiveRest {
  /** The next chunk, or nothing at the end. A failure is the `FetchFailure` the request would have thrown. */
  pull(): Promise<Uint8Array | undefined>;
  /** The body was read to its end. */
  finish(): void;
  /** The module stopped reading: the host's stream is let go. */
  abandon(): void;
}

function joined(chunks: Uint8Array[]): Uint8Array {
  const whole = new Uint8Array(chunks.reduce((total, chunk) => total + chunk.length, 0));
  let at = 0;
  for (const chunk of chunks) {
    whole.set(chunk, at);
    at += chunk.length;
  }
  return whole;
}

/** A response body as an async iterable of chunks, read once; `cancel` lets a body not read to its end go. */
export class ComponentBody {
  #chunks: Uint8Array[];
  #rest: LiveRest | undefined;
  #taken = false;

  constructor(chunks: Uint8Array[], rest?: LiveRest) {
    this.#chunks = chunks;
    this.#rest = rest;
  }

  [Symbol.asyncIterator](): AsyncGenerator<Uint8Array> {
    if (this.#taken) throw new TypeError('the response body was already read');
    this.#taken = true;
    return this.#stream();
  }

  async *#stream(): AsyncGenerator<Uint8Array> {
    let finished = false;
    try {
      for (const chunk of this.#chunks.splice(0)) yield chunk;
      for (;;) {
        const rest = this.#rest;
        const chunk = rest === undefined ? undefined : await rest.pull();
        if (chunk === undefined) break;
        yield chunk;
      }
      finished = true;
      this.#rest?.finish();
      this.#rest = undefined;
    } finally {
      if (!finished) this.cancel();
    }
  }

  /** The whole body. Taken once from the host, then the same bytes each time. */
  async whole(): Promise<Uint8Array> {
    if (this.#taken) throw new TypeError('the response body was already read as a stream');
    const rest = this.#rest;
    if (rest !== undefined) {
      for (;;) {
        const chunk = await rest.pull();
        if (chunk === undefined) break;
        this.#chunks.push(chunk);
      }
      rest.finish();
      this.#rest = undefined;
    }
    const whole = joined(this.#chunks);
    this.#chunks = whole.length === 0 ? [] : [whole];
    return whole;
  }

  async cancel(): Promise<void> {
    this.#chunks = [];
    this.#rest?.abandon();
    this.#rest = undefined;
    this.#taken = true;
  }
}

/** A response whose headers have arrived. A body the host sent in full within a small bound is whole (`bytes`); a longer one
 *  arrives in chunks through `body`, and `text`, `json` and `arrayBuffer` read what is left of it into memory. */
export class ComponentResponse {
  readonly ok: boolean;
  readonly statusText = '';
  readonly body: ComponentBody;

  constructor(
    readonly url: string,
    readonly status: number,
    readonly headers: ComponentHeaders,
    bytes: Uint8Array,
    rest?: LiveRest,
  ) {
    this.ok = status >= 200 && status < 300;
    this.body = new ComponentBody(bytes.length === 0 ? [] : [bytes], rest);
  }

  async text(): Promise<string> {
    return utf8.decoder.decode(await this.body.whole());
  }

  async json(): Promise<unknown> {
    return JSON.parse(utf8.decoder.decode(await this.body.whole()));
  }

  async arrayBuffer(): Promise<ArrayBuffer> {
    return (await this.body.whole()).slice().buffer;
  }
}

/**
 * A request the host refused or could not make, or one the module could not
 * build. `code` is the WASI case's tag (`DNS-error`, `forbidden`), a name for
 * a part of the request WASI refused without a tag (`invalid-authority`), or
 * `POLICY_REFUSAL_CODE` when the host denied the request by policy
 * (`HTTP-request-denied`: a host the module may not reach), or
 * `LIMIT_REACHED_CODE` when the host held it at the module's rate limits and
 * sent nothing (`connection-limit-reached`); `retryingFetch` retries neither.
 */
export class FetchFailure extends Error {
  constructor(
    message: string,
    readonly code: string,
  ) {
    super(message);
    this.name = 'FetchFailure';
  }
}

function field(value: unknown, name: string): unknown {
  return typeof value === 'object' && value !== null ? Reflect.get(value, name) : undefined;
}

/** The host name in a URL's authority, for a message: no user info, no port. */
function hostNamed(authority: string): string {
  const host = authority.slice(authority.lastIndexOf('@') + 1);
  return host.startsWith('[') ? host.slice(0, host.indexOf(']') + 1) : host.split(':')[0];
}

/** A WASI case's payload, for a message: `rcode NXDOMAIN, infoCode 3`. */
function detailOf(payload: unknown): string {
  if (typeof payload === 'string') return payload;
  if (typeof payload === 'number' || typeof payload === 'bigint') return String(payload);
  if (typeof payload !== 'object' || payload === null) return '';
  return Object.entries(payload)
    .filter(([, value]) => value !== undefined && value !== null)
    .map(([name, value]) => `${name} ${shown(value)}`)
    .join(', ');
}

/** The WASI `error-code` a host import threw for a request to `authority`, as an error. */
export function failureOf(error: unknown, authority: string): FetchFailure {
  const payload = field(error, 'payload');
  const tag = field(payload, 'tag');
  const host = hostNamed(authority);
  if (typeof tag !== 'string') {
    return new FetchFailure(`the request to ${host} failed: ${error instanceof Error ? error.message : String(error)}`, 'internal-error');
  }
  // Named with its port when it has one: a module may be lent one port of a host and not another.
  if (tag === 'HTTP-request-denied') return new FetchFailure(`this module may not reach ${authority.slice(authority.lastIndexOf('@') + 1)}: the host refused the request`, POLICY_REFUSAL_CODE);
  if (tag === 'connection-limit-reached') return new FetchFailure(`the request to ${host} was not sent: listen-fire held it at this module's rate limits and no place opened in time`, LIMIT_REACHED_CODE);
  const detail = detailOf(field(payload, 'val'));
  return new FetchFailure(`the request to ${host} failed: ${tag}${detail === '' ? '' : ` (${detail})`}`, tag);
}

/** A URL as a message may show it: without user info, which may hold a
 *  password. */
function withoutUserInfo(url: string): string {
  return url.replace(/^([a-z][a-z0-9+.-]*:\/\/)[^/?#]*@/i, '$1');
}

/** One step of building the request, its WASI refusal as a `FetchFailure`
 *  saying `refused`: the case's tag as its code when it has one, else `code`. */
function building<T>(refused: string, code: string, make: () => T): T {
  try {
    return make();
  } catch (error) {
    const payload = field(error, 'payload');
    const tag = field(payload, 'tag');
    const detail = typeof tag === 'string' ? tag : detailOf(payload);
    throw new FetchFailure(`${refused}${detail === '' ? '' : ` (${detail})`}`, typeof tag === 'string' ? tag : code);
  }
}

/** A response body up to this many bytes is read before `fetch` answers; a longer one is read as the module asks. */
const EAGER_BODY_BYTES = 1_048_576;

const couldNotSet = (part: string) => `fetch in a component could not set the request's ${part}`;

function methodOf(name: string): Method {
  const lower = name.toLowerCase();
  switch (lower) {
    case 'get':
    case 'head':
    case 'post':
    case 'put':
    case 'delete':
    case 'connect':
    case 'options':
    case 'trace':
    case 'patch':
      return { tag: lower };
    default:
      return { tag: 'other', val: name };
  }
}

export interface ComponentRequestInit {
  method?: string;
  headers?: HeadersInput;
  /** Bytes or text, a source read once (an async iterable, a `ReadableStream`), or a function that opens a source: the
   *  function is called again for each send, which is what lets a retry send the same body again. */
  body?: string | Uint8Array | ArrayBuffer | FileBytes | (() => FileBytes) | null;
}

/** A body ready to send: a fresh generator of pieces for each send, and its length when the module's bytes say it. */
interface OpenedBody {
  open(): AsyncGenerator<Uint8Array>;
  length?: number;
}

function isStreamLike(value: unknown): value is FileBytes {
  return typeof value === 'object' && value !== null && (typeof Reflect.get(value, Symbol.asyncIterator) === 'function' || typeof Reflect.get(value, 'getReader') === 'function');
}

function openedBody(body: ComponentRequestInit['body']): OpenedBody | undefined {
  if (body === undefined || body === null) return undefined;
  const bytes = typeof body === 'string' ? utf8.encoder.encode(body) : body instanceof Uint8Array ? body : body instanceof ArrayBuffer ? new Uint8Array(body) : undefined;
  if (bytes !== undefined) return { open: () => inPieces(bytes), length: bytes.length };
  if (typeof body === 'function') return { open: () => inPieces(body()) };
  if (isStreamLike(body)) return { open: () => inPieces(body) };
  throw new TypeError('fetch in a component sends a string, bytes, a source of bytes or a function that opens one');
}

function urlOf(input: string | { href: string } | { url: string }): string {
  if (typeof input === 'string') return input;
  return 'href' in input ? input.href : input.url;
}

/** `fetch` over the component's `wasi:http`: the host checks each request
 *  against the module's allowed hosts. */
export function componentFetch(imports: HttpImports) {
  const { wit } = imports;
  return async function fetch(input: string | { href: string } | { url: string }, init: ComponentRequestInit = {}): Promise<ComponentResponse> {
    const url = urlOf(input);
    const parts = /^(https?):\/\/([^/?#]+)([^#]*)/i.exec(url);
    if (parts === null) throw new TypeError(`fetch in a component needs an absolute http or https URL, not "${withoutUserInfo(url)}"`);
    const [, scheme, authority, pathWithQuery] = parts;

    const body = openedBody(init.body);
    const entries = [...headerEntries(init.headers)];
    const named = (header: string) => entries.some(([name]) => name.toLowerCase() === header);
    if (typeof init.body === 'string' && !named('content-type')) entries.push(['content-type', 'text/plain;charset=UTF-8']);
    if (body?.length !== undefined && !named('content-length')) entries.push(['content-length', String(body.length)]);
    const headers = building(couldNotSet('headers'), 'invalid-header', () =>
      imports.Fields.fromList(entries.map(([name, value]) => [name.toLowerCase(), utf8.encoder.encode(value)])),
    );

    // An async generator is the one body the build tool lowers without trapping in a world with stream functions.
    // What the author's own source throws reaches the author as it is, not as a failure of the request.
    let sourceFailed: { error: unknown } | undefined;
    const opened = body?.open();
    const contents =
      opened === undefined
        ? undefined
        : (async function* () {
            try {
              yield* opened;
            } catch (error) {
              sourceFailed = { error };
              throw error;
            }
          })();
    const trailers = wit.Future.from<TrailersOutcome>({ tag: 'ok' }, wit.Future.RESULT_OPTION_OTHER_ERROR_CODE);
    let response: Response;
    try {
      const [request, transmitted] = imports.Request.new(headers, contents, trailers.readable, undefined);
      // A failed transmission also fails `send`, which is where it is reported.
      transmitted.drop();
      building(couldNotSet('method'), 'invalid-method', () => request.setMethod(methodOf(init.method ?? 'GET')));
      building(couldNotSet('scheme'), 'invalid-scheme', () => request.setScheme(scheme.toLowerCase() === 'https' ? { tag: 'HTTPS' } : { tag: 'HTTP' }));
      building(
        authority.includes('@')
          ? `fetch in a component cannot send the user info in a URL to ${hostNamed(authority)}`
          : couldNotSet(`host, ${hostNamed(authority)}`),
        'invalid-authority',
        () => request.setAuthority(authority),
      );
      building(couldNotSet('path'), 'invalid-path', () => request.setPathWithQuery(pathWithQuery === '' ? '/' : pathWithQuery));
      response = await imports.send(request);
    } catch (error) {
      if (sourceFailed !== undefined) throw sourceFailed.error;
      throw error instanceof FetchFailure ? error : failureOf(error, authority);
    } finally {
      // The host may have answered, or failed, before it read the body to its end: the author's source is released either way.
      await contents?.return(undefined).catch(() => undefined);
    }

    const status = response.getStatusCode();
    const responseHeaders = new ComponentHeaders(response.getHeaders().copyAll().map(([name, value]) => [name, utf8.decoder.decode(value)]));
    let processed: (outcome: Outcome) => void = () => undefined;
    const finished = wit.Future.from<Outcome>(new Promise((resolve) => (processed = resolve)), wit.Future.RESULT_VOID_ERROR_CODE);
    const [stream, responseTrailers] = imports.Response.consumeBody(response, finished.readable);
    responseTrailers.drop();
    const chunks: Uint8Array[] = [];
    let held = 0;
    const incoming = stream[Symbol.asyncIterator]();
    const failed = (error: unknown): FetchFailure => {
      const failure = failureOf(error, authority);
      const reported: ErrorCode = { tag: 'internal-error', val: failure.message };
      processed({ tag: 'err', val: reported });
      return failure;
    };
    try {
      // A small body is read here whole, as it always was; one past the bound stays with the host and arrives as the module reads it.
      while (held < EAGER_BODY_BYTES) {
        const next = await incoming.next();
        if (next.done) {
          processed({ tag: 'ok' });
          return new ComponentResponse(url, status, responseHeaders, joined(chunks));
        }
        chunks.push(next.value);
        held += next.value.length;
      }
    } catch (error) {
      throw failed(error);
    }
    const rest: LiveRest = {
      async pull() {
        try {
          const next = await incoming.next();
          return next.done ? undefined : next.value;
        } catch (error) {
          throw failed(error);
        }
      },
      finish: () => processed({ tag: 'ok' }),
      abandon() {
        void incoming.return?.();
        stream.drop();
        processed({ tag: 'ok' });
      },
    };
    return new ComponentResponse(url, status, responseHeaders, joined(chunks), rest);
  };
}
