// `fetch` and `setTimeout`/`clearTimeout` for module code running inside a
// WebAssembly component. componentize-qjs (QuickJS) has neither built in, so
// they are written here over the component's own imports: `wasi:http` for
// requests (the host checks each one against the module's allowed hosts) and
// `wasi:clocks` for waits. Only what module-kit's `retryingFetch` and the
// adapters built on it use: a whole request body, a whole response body, no
// streaming and no abort signal.

import { Fields, Request as WasiRequest, Response as WasiResponse } from 'wasi:http/types@0.3.0';
import type { ByteStreamReader, FutureReader, Method, Outcome, TrailersOutcome } from 'wasi:http/types@0.3.0';
import { send } from 'wasi:http/client@0.3.0';
import { waitFor } from 'wasi:clocks/monotonic-clock@0.3.0';
import { POLICY_REFUSAL_CODE } from '../retry_fetch';

/** componentize-qjs's global `wit`: makers of component-model streams and futures. */
interface ComponentIntrinsics {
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

function isIntrinsics(value: unknown): value is ComponentIntrinsics {
  if (typeof value !== 'object' || value === null) return false;
  const stream: unknown = Reflect.get(value, 'Stream');
  const future: unknown = Reflect.get(value, 'Future');
  return (
    typeof stream === 'function' &&
    typeof Reflect.get(stream, 'U8') === 'number' &&
    typeof future === 'function' &&
    typeof Reflect.get(future, 'from') === 'function' &&
    typeof Reflect.get(future, 'RESULT_OPTION_OTHER_ERROR_CODE') === 'number' &&
    typeof Reflect.get(future, 'RESULT_VOID_ERROR_CODE') === 'number'
  );
}

function intrinsics(): ComponentIntrinsics {
  const wit: unknown = Reflect.get(globalThis, 'wit');
  if (!isIntrinsics(wit)) {
    throw new Error('installComponentGlobals runs only inside a component built by componentize-qjs against lf:module (no `wit` streams and futures here)');
  }
  return wit;
}

// QuickJS has no TextEncoder or TextDecoder.
function encodeUtf8(text: string): Uint8Array {
  const bytes: number[] = [];
  for (const char of text) {
    const point = char.codePointAt(0) ?? 0xfffd;
    if (point < 0x80) bytes.push(point);
    else if (point < 0x800) bytes.push(0xc0 | (point >> 6), 0x80 | (point & 0x3f));
    else if (point < 0x10000) bytes.push(0xe0 | (point >> 12), 0x80 | ((point >> 6) & 0x3f), 0x80 | (point & 0x3f));
    else bytes.push(0xf0 | (point >> 18), 0x80 | ((point >> 12) & 0x3f), 0x80 | ((point >> 6) & 0x3f), 0x80 | (point & 0x3f));
  }
  return new Uint8Array(bytes);
}

function decodeUtf8(bytes: Uint8Array): string {
  let text = '';
  for (let at = 0; at < bytes.length; ) {
    const lead = bytes[at];
    const length = lead < 0x80 ? 1 : lead >= 0xf0 ? 4 : lead >= 0xe0 ? 3 : lead >= 0xc0 ? 2 : 0;
    let point = length === 1 ? lead : length === 0 ? -1 : lead & (0xff >> (length + 1));
    for (let next = 1; point >= 0 && next < length; next++) {
      const byte = bytes[at + next];
      point = byte !== undefined && (byte & 0xc0) === 0x80 ? (point << 6) | (byte & 0x3f) : -1;
    }
    text += point < 0 ? '�' : String.fromCodePoint(point);
    at += Math.max(1, point < 0 ? 1 : length);
  }
  return text;
}

type HeadersInput = Record<string, string> | Array<[string, string]> | { forEach(each: (value: string, name: string) => void): void };

function headerEntries(input: HeadersInput | undefined): Array<[string, string]> {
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
class ComponentHeaders {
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

/** A response whose body has already arrived whole. */
class ComponentResponse {
  readonly ok: boolean;
  readonly statusText = '';

  constructor(
    readonly url: string,
    readonly status: number,
    readonly headers: ComponentHeaders,
    readonly bytes: Uint8Array,
  ) {
    this.ok = status >= 200 && status < 300;
  }

  async text(): Promise<string> {
    return decodeUtf8(this.bytes);
  }

  async json(): Promise<unknown> {
    return JSON.parse(decodeUtf8(this.bytes));
  }

  async arrayBuffer(): Promise<ArrayBuffer> {
    return this.bytes.slice().buffer;
  }
}

/**
 * A request the host refused or could not complete. `code` is the WASI
 * `error-code` case, or `POLICY_REFUSAL_CODE` when the host denied the request
 * by policy (`HTTP-request-denied`: a host the module may not reach), which
 * `retryingFetch` never retries.
 */
class FetchFailure extends Error {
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

/** The WASI `error-code` a host import threw for a request to `authority`, as an error. */
function failureOf(error: unknown, authority: string): FetchFailure {
  const payload = field(error, 'payload');
  const tag = field(payload, 'tag');
  if (typeof tag !== 'string') return new FetchFailure(error instanceof Error ? error.message : String(error), 'internal-error');
  if (tag === 'HTTP-request-denied') return new FetchFailure(`this module may not reach ${hostNamed(authority)}: the host refused the request`, POLICY_REFUSAL_CODE);
  const detail = field(payload, 'val');
  return new FetchFailure(typeof detail === 'string' && detail !== '' ? detail : `the request failed: ${tag}`, tag);
}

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

interface ComponentRequestInit {
  method?: string;
  headers?: HeadersInput;
  body?: string | Uint8Array | ArrayBuffer | null;
}

function bodyBytes(body: ComponentRequestInit['body']): Uint8Array | undefined {
  if (body === undefined || body === null) return undefined;
  if (typeof body === 'string') return encodeUtf8(body);
  if (body instanceof Uint8Array) return body;
  if (body instanceof ArrayBuffer) return new Uint8Array(body);
  throw new TypeError('fetch in a component sends a string or bytes body only');
}

function urlOf(input: string | { href: string } | { url: string }): string {
  if (typeof input === 'string') return input;
  return 'href' in input ? input.href : input.url;
}

async function componentFetch(input: string | { href: string } | { url: string }, init: ComponentRequestInit = {}): Promise<ComponentResponse> {
  const wit = intrinsics();
  const url = urlOf(input);
  const parts = /^(https?):\/\/([^/?#]+)([^#]*)/i.exec(url);
  if (parts === null) throw new TypeError(`fetch in a component needs an absolute http or https URL, not "${url}"`);
  const [, scheme, authority, pathWithQuery] = parts;

  const body = bodyBytes(init.body);
  const entries = [...headerEntries(init.headers)];
  const named = (header: string) => entries.some(([name]) => name.toLowerCase() === header);
  if (typeof init.body === 'string' && !named('content-type')) entries.push(['content-type', 'text/plain;charset=UTF-8']);
  if (body !== undefined && !named('content-length')) entries.push(['content-length', String(body.length)]);
  const headers = Fields.fromList(entries.map(([name, value]) => [name.toLowerCase(), encodeUtf8(value)]));

  let contents: ByteStreamReader | undefined;
  if (body !== undefined) {
    const { readable, writable } = wit.Stream(wit.Stream.U8);
    contents = readable;
    void writable.writeAll(body).finally(() => writable.drop());
  }
  const trailers = wit.Future.from<TrailersOutcome>({ tag: 'ok' }, wit.Future.RESULT_OPTION_OTHER_ERROR_CODE);
  const [request, transmitted] = WasiRequest.new(headers, contents, trailers.readable, undefined);
  // A failed transmission also fails `send`, which is where it is reported.
  transmitted.drop();
  request.setMethod(methodOf(init.method ?? 'GET'));
  request.setScheme(scheme.toLowerCase() === 'https' ? { tag: 'HTTPS' } : { tag: 'HTTP' });
  request.setAuthority(authority);
  request.setPathWithQuery(pathWithQuery === '' ? '/' : pathWithQuery);

  let response: WasiResponse;
  try {
    response = await send(request);
  } catch (error) {
    throw failureOf(error, authority);
  }

  const status = response.getStatusCode();
  const responseHeaders = new ComponentHeaders(response.getHeaders().copyAll().map(([name, value]) => [name, decodeUtf8(value)]));
  let processed: (outcome: Outcome) => void = () => undefined;
  const finished = wit.Future.from<Outcome>(new Promise((resolve) => (processed = resolve)), wit.Future.RESULT_VOID_ERROR_CODE);
  const [stream, responseTrailers] = WasiResponse.consumeBody(response, finished.readable);
  responseTrailers.drop();
  const chunks: Uint8Array[] = [];
  try {
    for await (const chunk of stream) chunks.push(chunk);
  } catch (error) {
    const failure = failureOf(error, authority);
    processed({ tag: 'err', val: { tag: 'internal-error', val: failure.message } });
    throw failure;
  }
  processed({ tag: 'ok' });

  const bytes = new Uint8Array(chunks.reduce((total, chunk) => total + chunk.length, 0));
  let at = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, at);
    at += chunk.length;
  }
  return new ComponentResponse(url, status, responseHeaders, bytes);
}

const pendingTimers = new Map<number, { cancel?(): void }>();
let lastTimer = 0;

function componentSetTimeout<A extends unknown[]>(callback: (...args: A) => void, ms?: number, ...args: A): number {
  const id = ++lastTimer;
  const delay = typeof ms === 'number' && ms > 0 ? Math.ceil(ms) : 0;
  const wait = waitFor(BigInt(delay) * 1_000_000n);
  pendingTimers.set(id, wait);
  wait.then(
    () => {
      if (pendingTimers.delete(id)) callback(...args);
    },
    () => pendingTimers.delete(id),
  );
  return id;
}

function componentClearTimeout(id: number | undefined): void {
  if (id === undefined) return;
  const wait = pendingTimers.get(id);
  if (wait === undefined) return;
  pendingTimers.delete(id);
  // Cancels the wait only from the `handle` call that started it; elsewhere
  // the wait runs out unseen.
  wait.cancel?.();
}

/** Sets global `fetch`, `setTimeout` and `clearTimeout` for the component's module code. */
export function installComponentGlobals(): void {
  intrinsics();
  // Reflect.set, not assignment: these are the subsets above, not the DOM's
  // fetch and timers the type checker knows.
  Reflect.set(globalThis, 'fetch', componentFetch);
  Reflect.set(globalThis, 'setTimeout', componentSetTimeout);
  Reflect.set(globalThis, 'clearTimeout', componentClearTimeout);
}
