// A fetch that sends a request again after a transient failure. Transient is
// a 429, a 5xx (not 501) or a network error; every other status returns to the
// caller as it is. The wait before a retry is exponential with full jitter,
// or, on a 429 or 503, as long as the server's Retry-After asked (seconds or
// an HTTP date, `vendorWaitMs`), or as long as the module's `askedWaitSeconds`
// reads from the answer when the vendor states it elsewhere. Attempts and total waiting are both capped so
// a run is never stalled past the call that holds it; past either, the error
// says which status, how many attempts and how long was waited.
//
// A write is not sent again just because it failed: a create answered 500 may
// have been applied, and sending it again could apply it twice. With no
// `mayRetry` the standard (`resendsSafely`) decides: a write is sent again only
// when the vendor refused it (429), when the connection was never made, or when
// it carries the repeat header the module declares in its package.json; any
// other failure stops it with `WriteMayHaveAppliedError`, the vendor's answer
// (up to 300 characters) in its message and its status as a field. A write
// whose retries are spent says "not applied" only if no attempt could have
// reached the vendor. A caller's own `mayRetry` replaces the standard entirely.
//
// A request the host cut or ended (`endedByHost`) is never sent again: a read
// fails once with the host's text, a write may have been applied.
//
// An error carrying `LIMIT_REACHED_CODE` is the host's answer that the module's
// rate limits gave the request no place in time. The host already waited as long
// as it allows and never sent the request, so it is thrown at once, and a write
// that met it is reported as not applied.
//
// An error carrying `POLICY_REFUSAL_CODE` is a refusal, not a network error,
// and is thrown at once. So is an error named `AbortError`: an aborted request
// ends the retries.
//
// Wrap `ctx.fetch`, not the global one: each retry then asks the host's limits
// door again (a module that declares `hostLimits`), and a 429 or 503 the
// server answered with a Retry-After has already been reported there as a
// throttle by the time this waits.

import { namedWaitOrLeastMs, vendorWaitMs } from 'module-runtime/vendor_wait';

import { canBeSentAgain, type StreamingFetch, type StreamingRequestInit } from './request_body';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from './write_outcome';

export type AttemptFailure = { kind: 'status'; status: number; retryAfterMs?: number } | { kind: 'network'; error: unknown };

/** A request a module's package.json names: the method (any case) and a path
 *  that the request's path ends with, `{name}` standing for any one segment. */
export interface RequestPattern {
  method: string;
  path: string;
}

/** The requests a module declares in its package.json (`lf.kit`), which the
 *  module test kit reads too. */
export interface DeclaredRequests {
  /** A header that makes a write safe to send again (an idempotency key). */
  repeatHeader?: string;
  /** Requests that only read although they are not GET or HEAD (a query sent as POST). */
  onlyReads?: readonly RequestPattern[];
}

/** What `onRetry` is told before each wait. */
export interface RetryNote {
  attempt: number;
  of: number;
  waitMs: number;
  because: string;
}

export interface RetryFetchOptions {
  /** Tries in all, the first included. Default: 4. */
  attempts?: number;
  /** The ceiling of the first wait; each next one doubles. Default: 500. */
  baseDelayMs?: number;
  /** The ceiling of any one wait the server did not ask for. Default: 8000. */
  maxDelayMs?: number;
  /** The wait before retrying a 429 that names no Retry-After, for a vendor
   *  that documents a fixed penalty instead (Airtable: 30 s). Default: the
   *  exponential wait any other transient failure gets. */
  rateLimitWaitMs?: number;
  /** For a vendor that states how long to wait somewhere other than the
   *  `Retry-After` header (a field in the answer's body). Asked of a 429 or a
   *  503 that has no `Retry-After`, and handed a copy of the answer, so reading
   *  its body leaves the caller's to read. Answer the wait in seconds, or
   *  nothing when the answer does not say: the wait is then the same as with no
   *  function. A wait you answer is used as a `Retry-After` of that many seconds
   *  would be: at least 1 s, at most 120 s, and a wait past the budget fails the
   *  call at once. A function that throws answers nothing; a number that is
   *  not a wait (NaN, below 0) is logged and taken as 1 s. */
  askedWaitSeconds?: (answer: Response) => number | undefined | Promise<number | undefined>;
  /** The most all waiting may add up to; a Retry-After past what is left
   *  fails at once rather than waiting. Default: 20000. */
  budgetMs?: number;
  /** Whether a failed attempt may be sent again, asked only of a transient
   *  failure. Default: `resendsSafely`, which sends a read again always and a
   *  write only where that cannot apply it twice. A refusal returns the failed
   *  response (or rethrows the network error) as it is. Given, it replaces the
   *  default entirely. */
  mayRetry?: (failure: AttemptFailure, init: StreamingRequestInit | undefined) => boolean;
  /** The module's declared requests (`declaredRequests` of its package.json),
   *  which the default rule reads. */
  declared?: DeclaredRequests;
  /** Told before each wait. */
  onRetry?: (retry: RetryNote) => void;
  sleep?: (ms: number) => Promise<void>;
  now?: () => number;
  random?: () => number;
}

/** The retries were spent, or the server asked for more waiting than allowed. */
export class RetriesExhaustedError extends Error {
  constructor(
    message: string,
    readonly details: { status?: number; attempts: number; waitedMs: number; cause?: unknown },
  ) {
    super(message, details.cause === undefined ? undefined : { cause: details.cause });
    this.name = 'RetriesExhaustedError';
  }
  get status(): number | undefined {
    return this.details.status;
  }
  get attempts(): number {
    return this.details.attempts;
  }
}

/** The system error code under a failed fetch (`ECONNREFUSED`), if it has one. */
export function networkErrorCode(error: unknown): string | undefined {
  // Duck-typed: an error from the runtime's own fetch is not `instanceof Error`
  // in a test sandbox's realm.
  for (let e: unknown = error, depth = 0; typeof e === 'object' && e !== null && depth < 4; e = Reflect.get(e, 'cause'), depth++) {
    const code: unknown = Reflect.get(e, 'code');
    if (typeof code === 'string') return code;
  }
  return undefined;
}

/** The `code` a host sets on the error its fetch throws when it refuses a
 *  request by policy (a non-public address, a disallowed scheme). A refusal is
 *  deterministic, so it is never retried and its own message reaches the caller. */
export const POLICY_REFUSAL_CODE = 'LF_POLICY_REFUSAL';

/** The `code` of the error a component's fetch throws when the host's gate held
 *  the request at the module's declared rate limits (`hostLimits`) and no place
 *  opened within the longest wait, or the limiter failed. The request was never
 *  sent, and the host has already waited, so it is never retried. */
export const LIMIT_REACHED_CODE = 'LF_LIMIT_REACHED';

/** Whether `error`, or a cause under it, is the host's gate refusing the request at the module's rate limits. */
export function isLimitReached(error: unknown): boolean {
  return networkErrorCode(error) === LIMIT_REACHED_CODE;
}

/** Whether `error`, or a cause under it, is a host's refusal by policy. */
export function isPolicyRefusal(error: unknown): boolean {
  return networkErrorCode(error) === POLICY_REFUSAL_CODE;
}

// The host owns these texts (crates/module-component) and sets no code on them: they reach the module as the detail of an
// internal error, so they are matched as they are said.
const HOST_REFUSED_TEXT = 'listen-fire refused this request:';
/** What a host says to a request it cut because the call it was made for passed its deadline (listen-fire's tool says it in crates/module-component; a Node host says these same words). */
export const HOST_CALL_PAST_DEADLINE = 'listen-fire stopped this request: the call it was made for passed its deadline';
/** What a host says to a request it refuses because the call it was made for has ended. */
export const HOST_CALL_ENDED = `${HOST_REFUSED_TEXT} the call it was made for has ended`;
/** How a host says a call cannot read a file a vendor holds (`crates/lf/src/files_lending.rs`, and the kit's own lending): a refusal no second try changes, said to a module that streams the file as a request's body. */
export function vendorFileRefusal(adapterType: string): string {
  return `this file is held by "${adapterType}", not by this host's file store, so a call cannot read it here`;
}
// Each is the whole sentence the host owns, so a vendor's own words that happen to contain a part of one are not taken for it.
const HOST_CUT_TEXTS: readonly RegExp[] = [
  /listen-fire refused this request:/,
  /this file is held by "[^"]*", not by this host's file store, so a call cannot read it here/,
  /listen-fire stopped this request:/,
  /this call moved \d+ bytes of files, the most one call may/,
  /a request to \S+ was made by work that belongs to no call of "[^"]*"/,
];

/** Whether the host itself ended or refused the request (the call is over, past its deadline or past its total, or the work belongs to no call). The same request sent again meets the same host. */
export function endedByHost(error: unknown): boolean {
  const message: unknown = typeof error === 'object' && error !== null ? Reflect.get(error, 'message') : undefined;
  return typeof message === 'string' && HOST_CUT_TEXTS.some((text) => text.test(message));
}

/** Whether the host refused the request before sending it, so a write that met it changed nothing. */
function hostRefusedUnsent(error: unknown): boolean {
  const message: unknown = typeof error === 'object' && error !== null ? Reflect.get(error, 'message') : undefined;
  return typeof message === 'string' && message.includes(HOST_REFUSED_TEXT);
}

/** The module's declared facts, from its package.json's `lf.kit`; {} when it declares none. */
export function declaredRequests(packageJson: unknown): DeclaredRequests {
  const kit = Reflect.get(Object(Reflect.get(Object(packageJson), 'lf') ?? {}), 'kit');
  if (kit === undefined || kit === null) return {};
  const repeatHeader: unknown = Reflect.get(Object(kit), 'repeatHeader');
  const onlyReads: unknown = Reflect.get(Object(kit), 'onlyReads');
  if (repeatHeader !== undefined && typeof repeatHeader !== 'string') throw new Error('lf.kit.repeatHeader must be text');
  if (onlyReads !== undefined && !Array.isArray(onlyReads)) throw new Error('lf.kit.onlyReads must be a list');
  return {
    ...(repeatHeader === undefined ? {} : { repeatHeader }),
    ...(onlyReads === undefined ? {} : { onlyReads: onlyReads.map(requestPattern) }),
  };
}

function requestPattern(item: unknown): RequestPattern {
  const method: unknown = Reflect.get(Object(item), 'method');
  const path: unknown = Reflect.get(Object(item), 'path');
  if (typeof method !== 'string' || typeof path !== 'string') throw new Error('lf.kit.onlyReads items need a text method and a text path');
  return { method, path };
}

const segments = (path: string): string[] => path.split('/').filter((segment) => segment !== '');

/** The same rule as the module test kit's: the method in any case, and a path
 *  that ends with the pattern's segments. The ending lets one pattern serve
 *  the kit, which sees the fake's path prefix, and this helper, which sees the
 *  vendor's whole URL. */
function patternMatches(pattern: RequestPattern, method: string, path: string): boolean {
  if (pattern.method.toUpperCase() !== method.toUpperCase()) return false;
  const wanted = segments(pattern.path);
  const actual = segments(path);
  if (actual.length < wanted.length) return false;
  const tail = actual.slice(actual.length - wanted.length);
  return wanted.every((want, i) => (want.startsWith('{') && want.endsWith('}')) || want === tail[i]);
}

const pathOf = (url: string): string => new URL(url, 'http://placeholder.invalid').pathname;

/** GET and HEAD, and a declared request that only reads. Same matching rule as the kit. */
export function isRead(method: string, url: string, declared: DeclaredRequests): boolean {
  const upper = method.toUpperCase();
  if (upper === 'GET' || upper === 'HEAD') return true;
  const path = pathOf(url);
  return (declared.onlyReads ?? []).some((pattern) => patternMatches(pattern, upper, path));
}

/** A connection that was never made: ECONNREFUSED, ENOTFOUND, and WASI's connection-refused, DNS-error, destination-not-found. */
export function neverConnected(error: unknown): boolean {
  const code = networkErrorCode(error);
  return code === 'ECONNREFUSED' || code === 'ENOTFOUND' || code === 'connection-refused' || code === 'DNS-error' || code === 'destination-not-found';
}

/** The vendor refused the attempt (429) or never received it, so it changed nothing there. */
function changedNothing(failure: AttemptFailure): boolean {
  return failure.kind === 'status' ? failure.status === 429 : neverConnected(failure.error);
}

/** The standard: a read is sent again on any passing failure; a write only when the vendor refused it (429) or never received it, or it carries the declared repeat header. */
export function resendsSafely(failure: AttemptFailure, request: { read: boolean; repeatable: boolean }): boolean {
  return request.read || request.repeatable || changedNothing(failure);
}

const ANSWER_CHARACTERS = 300;
// A vendor may send its status and then stall the body: the failed write must not wait on it.
const ANSWER_DEADLINE_MS = 2000;

/** Up to 300 characters of a failed answer's body, or nothing if it is not read within 2 seconds; the body is let go after. */
async function answerText(response: Response | undefined): Promise<string> {
  if (response === undefined) return '';
  // A component's response has no body stream at all, so its `body` is undefined rather than null.
  const body: ReadableStream<Uint8Array> | null | undefined = response.body;
  // A module built as a WebAssembly component may run where a body has no reader, or there is no TextDecoder:
  // there only the deadline bounds the read.
  const reader = body !== null && body !== undefined && typeof Reflect.get(body, 'getReader') === 'function' && typeof TextDecoder === 'function' ? body.getReader() : undefined;
  const reading = reader === undefined ? response.text().then((text) => text.slice(0, ANSWER_CHARACTERS)) : firstCharacters(reader);
  let timer: ReturnType<typeof setTimeout> | undefined;
  const gaveUp = new Promise<string>((done) => {
    timer = setTimeout(() => done(''), ANSWER_DEADLINE_MS);
  });
  try {
    return await Promise.race([reading.catch(() => ''), gaveUp]);
  } finally {
    clearTimeout(timer);
    await (reader ?? body)?.cancel().catch(() => undefined);
  }
}

async function firstCharacters(reader: ReadableStreamDefaultReader<Uint8Array>): Promise<string> {
  const decoder = new TextDecoder();
  let text = '';
  while (text.length < ANSWER_CHARACTERS) {
    const { done, value } = await reader.read();
    if (done) return (text + decoder.decode()).slice(0, ANSWER_CHARACTERS);
    text = (text + decoder.decode(value, { stream: true })).slice(0, ANSWER_CHARACTERS);
  }
  return text;
}

function describeRequest(input: Parameters<typeof fetch>[0], init: StreamingRequestInit | undefined, declared: DeclaredRequests): { method: string; path: string; read: boolean; repeatable: boolean } {
  // Duck-typed like `networkErrorCode`: a Request or URL from a test sandbox's realm is not `instanceof` ours.
  const url = typeof input === 'string' ? input : 'url' in input ? input.url : input.href;
  const method = (init?.method ?? (typeof input === 'object' && 'method' in input ? input.method : 'GET')).toUpperCase();
  const headers = init?.headers ?? (typeof input === 'object' && 'headers' in input ? input.headers : undefined);
  return {
    method,
    path: pathOf(url),
    read: isRead(method, url, declared),
    repeatable: declared.repeatHeader !== undefined && carries(headers, declared.repeatHeader),
  };
}

function isHeadersLike(headers: HeadersInit): headers is Headers {
  return typeof Reflect.get(headers, 'forEach') === 'function';
}

/** Read without `Headers`: a module built as a WebAssembly component runs where there is none. */
function carries(headers: HeadersInit | undefined, name: string): boolean {
  if (headers === undefined) return false;
  const names: string[] = [];
  if (Array.isArray(headers)) names.push(...headers.map(([key]) => key));
  else if (isHeadersLike(headers)) headers.forEach((_value, key) => names.push(key));
  else names.push(...Object.keys(headers));
  return names.some((key) => key.toLowerCase() === name.toLowerCase());
}

function transient(status: number): boolean {
  return status === 429 || (status >= 500 && status !== 501);
}

/** The module's own reading of a wait the vendor stated outside `Retry-After`, put through the one reader of a named wait
 *  (`namedWaitOrLeastMs`) so it gets the header's clamps. A function that answers nothing or throws asks nothing; a number it
 *  answers that is not a wait (NaN, below 0) is said and taken as the least wait. */
async function statedWaitMs(response: Response, read: RetryFetchOptions['askedWaitSeconds'], at: number): Promise<number | undefined> {
  if (read === undefined) return undefined;
  // A response from a WebAssembly component has no `clone`, and its body can be read again as it is.
  const answer = typeof Reflect.get(response, 'clone') === 'function' ? response.clone() : response;
  try {
    const stated = await read(answer);
    return namedWaitOrLeastMs({ seconds: stated }, { where: 'askedWaitSeconds', now: at });
  } catch {
    return undefined;
  } finally {
    // Let this half of the copied body go without waiting: a half's cancel settles only once the other half is let go too, and the caller does that.
    if (answer !== response) void answer.body?.cancel().catch(() => undefined);
  }
}

const seconds = (ms: number): string => `${(ms / 1000).toFixed(1)}s`;

// The fetch that comes out takes the bodies the fetch that went in takes and no more: a standard fetch wrapped here still refuses a streamed body.
export function retryingFetch<F extends StreamingFetch>(fetchImpl: F, options?: RetryFetchOptions): F;
export function retryingFetch(fetchImpl: StreamingFetch, options: RetryFetchOptions = {}): StreamingFetch {
  const attempts = options.attempts ?? 4;
  const base = options.baseDelayMs ?? 500;
  const cap = options.maxDelayMs ?? 8000;
  const budget = options.budgetMs ?? 20_000;
  const sleep = options.sleep ?? ((ms: number) => new Promise<void>((done) => setTimeout(done, ms)));
  const now = options.now ?? Date.now;
  const random = options.random ?? Math.random;
  const declared = options.declared ?? {};

  return async (input, init) => {
    const request = describeRequest(input, init, declared);
    let waited = 0;
    // Any attempt that may have reached the vendor makes the whole write "may have been applied",
    // whatever the last attempt's failure was.
    let mayHaveReached = false;
    for (let attempt = 1; ; attempt++) {
      let failure: AttemptFailure;
      let response: Response | undefined;
      let thrown: unknown;
      try {
        response = await fetchImpl(input, init);
        if (!transient(response.status)) return response;
        const rateLimited = response.status === 429 || response.status === 503;
        const asked = !rateLimited ? undefined : (vendorWaitMs(response, now()) ?? (await statedWaitMs(response, options.askedWaitSeconds, now())));
        failure = { kind: 'status', status: response.status, ...(asked === undefined ? {} : { retryAfterMs: asked }) };
      } catch (error) {
        if (typeof error === 'object' && error !== null && Reflect.get(error, 'name') === 'AbortError') throw error;
        if (isPolicyRefusal(error)) throw error;
        if (isLimitReached(error)) {
          if (request.read) throw error;
          throw new WriteNotAppliedError(`${request.method} ${request.path}: ${describeNetwork(error)}; the write was not applied`, { cause: error });
        }
        if (endedByHost(error)) {
          if (request.read) throw error;
          // The host says "refused" only for a request it never sent.
          if (hostRefusedUnsent(error)) throw new WriteNotAppliedError(`${request.method} ${request.path}: ${describeNetwork(error)}; the write was not applied`, { cause: error });
          throw new WriteMayHaveAppliedError(`${request.method} ${request.path}: network error (${describeNetwork(error)}); the write may have been applied, so it was not sent again`, { cause: error });
        }
        thrown = error;
        failure = { kind: 'network', error };
      }
      const because = failure.kind === 'status' ? `HTTP ${failure.status}` : `network error (${describeNetwork(failure.error)})`;
      const status = failure.kind === 'status' ? { status: failure.status } : { cause: failure.error };
      if (!changedNothing(failure)) mayHaveReached = true;
      if (options.mayRetry === undefined) {
        if (!resendsSafely(failure, request)) {
          const body = await answerText(response);
          throw new WriteMayHaveAppliedError(`${request.method} ${request.path}: ${because}${body === '' ? '' : `: ${body}`}; the write may have been applied, so it was not sent again`, status);
        }
      } else if (options.mayRetry(failure, init) === false) {
        if (response !== undefined) return response;
        throw thrown;
      }

      const exhausted = async (why: string): Promise<never> => {
        const body = await answerText(response);
        const spent = new RetriesExhaustedError(`${because} ${why}${body === '' ? '' : `: ${body}`}`, { ...status, attempts: attempt, waitedMs: waited });
        if (options.mayRetry !== undefined || request.read) throw spent;
        const outcome = { cause: spent, ...(failure.kind === 'status' ? { status: failure.status } : {}) };
        if (!mayHaveReached) throw new WriteNotAppliedError(`${request.method} ${request.path}: ${spent.message}; the write was not applied`, outcome);
        throw new WriteMayHaveAppliedError(`${request.method} ${request.path}: ${spent.message}; the write may have been applied`, outcome);
      };
      // A body read once is gone after the first send; a function that opens a source, or bytes, send it whole again.
      if (!canBeSentAgain(init?.body)) return exhausted('(the request body can be read only once, so it could not be sent again)');
      if (attempt >= attempts) return exhausted(`after ${attempt} attempts (waited ${seconds(waited)})`);

      const asked = failure.kind === 'status' ? failure.retryAfterMs : undefined;
      const penalty = failure.kind === 'status' && failure.status === 429 ? options.rateLimitWaitMs : undefined;
      const wait = asked ?? penalty ?? Math.round(random() * Math.min(cap, base * 2 ** (attempt - 1)));
      if (waited + wait > budget) {
        return exhausted(asked === undefined ? `after ${attempt} attempts (waited ${seconds(waited)})` : `(the server asked to wait ${asked / 1000}s, over the retry budget of ${budget / 1000}s)`);
      }
      await response?.body?.cancel().catch(() => undefined);
      options.onRetry?.({ attempt, of: attempts, waitMs: wait, because });
      waited += wait;
      await sleep(wait);
    }
  };
}

function describeNetwork(error: unknown): string {
  const message = typeof error === 'object' && error !== null && typeof Reflect.get(error, 'message') === 'string' ? String(Reflect.get(error, 'message')) : String(error);
  const code = networkErrorCode(error);
  return code === undefined ? message : `${message}, ${code}`;
}
