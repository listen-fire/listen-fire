// One request to the Gemini API that reads a file: `POST
// /v1beta/models/<model>:generateContent`, the file inline, the answer read
// whole. The key goes in the `x-goog-api-key` header, so no address holds it.
// A failed request is retried with the attempts and delays of
// packages/anthropic/behaviour.json (the numbers the shared client retries by):
// only a timeout, a conflict, a 429, a 5xx or a lost connection is retried.

import { endedByHost } from '@listen-fire/module-kit/retry_fetch';

import behaviour from './behaviour.json';

const API_VERSION = 'v1beta';
const CONNECT_FAILED = 'could not connect to the Gemini API';
const CONNECTION_CUT = 'the connection to the Gemini API was cut';
const CALL_OVER = 'the host ended the call this request was made for (the Gemini API)';
const TIMED_OUT = 'the request to the Gemini API timed out';
const NO_ANSWER = 'the Gemini API answered with neither text nor token counts';

export interface TokenCounts {
  /** Prompt tokens not read from the vendor's cache. */
  inputTokens: number;
  /** Candidate tokens, and thought tokens (billed as output). */
  outputTokens: number;
  cacheReadTokens: number;
}

export interface Backoff {
  attempts: number;
  initialDelayMs: number;
  multiple: number;
  rateLimitWaitMs: number;
}

export const BEHAVIOUR_BACKOFF: Backoff = behaviour.retry;

/** What a reply offers: the kit's component `fetch` and Node's both answer this. */
export interface FetchedReply {
  status: number;
  headers: { get(name: string): string | null };
  text(): Promise<string>;
}

export type Fetch = (url: string, init: { method: string; headers: Record<string, string>; body: string }) => Promise<FetchedReply>;

/** Everything the client reaches out through. */
export interface Transport {
  fetch: Fetch;
  /** The API root, without the version: https://generativelanguage.googleapis.com, or the host's override (a proxy, a test fake). */
  baseUrl: string;
  apiKey: string;
  backoff: Backoff;
  sleep(ms: number): Promise<void>;
  requestTimeoutMs: number;
  now(): number;
}

/** A read that failed: the message is the run's failure, and holds no run of 6 or more characters of the key. `usage` is
 *  what the vendor counted, and so billed, over every attempt whose answer carried its token counts. */
export class ReadFailure extends Error {
  constructor(
    message: string,
    readonly usage: TokenCounts,
  ) {
    super(message);
    this.name = 'ReadFailure';
  }
}

const NO_TOKENS: TokenCounts = { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0 };

function added(one: TokenCounts, other: TokenCounts): TokenCounts {
  return { inputTokens: one.inputTokens + other.inputTokens, outputTokens: one.outputTokens + other.outputTokens, cacheReadTokens: one.cacheReadTokens + other.cacheReadTokens };
}

export interface ReadRequest {
  model: string;
  system: string;
  file: { mimeType: string; data: string };
  instruction: string;
  maxTokens: number;
}

export interface ReadReply {
  text: string;
  usage: TokenCounts;
}

// ── The key, taken out of any text that leaves ──────────────────────────────

const KEY_MARK = '[the api_key setting]';
/** The shortest run of the key that is taken out wherever it appears. */
const KEY_RUN = 6;
/** The most of a message shown, and what ends one that was cut there. */
const MOST_SHOWN = 2_000;
const CUT_MARK = '… (cut at 2,000 characters)';

/** `whole` with every run of 6 or more characters that also appears in the key taken out (each stretch of such runs becomes one mark). */
export function withoutKey(whole: string, apiKey: string): string {
  const words = whole.length > MOST_SHOWN ? whole.slice(0, MOST_SHOWN) : whole;
  const ending = words === whole ? '' : CUT_MARK;
  if (apiKey === '') return `${words}${ending}`;
  if (apiKey.length < KEY_RUN) return `${words.split(apiKey).join(KEY_MARK)}${ending}`;
  const runs = new Set<string>();
  for (let at = 0; at + KEY_RUN <= apiKey.length; at += 1) runs.add(apiKey.slice(at, at + KEY_RUN));
  const taken = new Array<boolean>(words.length).fill(false);
  for (let at = 0; at + KEY_RUN <= words.length; at += 1) {
    if (runs.has(words.slice(at, at + KEY_RUN))) taken.fill(true, at, at + KEY_RUN);
  }
  let kept = '';
  for (let at = 0; at < words.length; at += 1) {
    if (!taken[at]) kept += words[at];
    else if (at === 0 || !taken[at - 1]) kept += KEY_MARK;
  }
  return `${kept}${ending}`;
}

// ── The reply ───────────────────────────────────────────────────────────────

function field(value: unknown, name: string): unknown {
  return typeof value === 'object' && value !== null ? Reflect.get(value, name) : undefined;
}

function textOf(value: unknown): string | undefined {
  return typeof value === 'string' && value !== '' ? value : undefined;
}

function countOf(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : undefined;
}

type RequestError =
  | { kind: 'http'; status: number; message: string; retryAfterMs?: number }
  | { kind: 'connection'; message: string; retryable: boolean }
  | { kind: 'answer'; message: string }
  | { kind: 'truncated'; message: string };

/** One attempt's outcome; a failure carries the token counts its answer carried, if it carried any. */
type Read = { ok: true; reply: ReadReply } | { ok: false; error: RequestError; usage?: TokenCounts };

function parsed(body: string): { ok: true; value: unknown } | { ok: false } {
  try {
    return { ok: true, value: JSON.parse(body) };
  } catch {
    return { ok: false };
  }
}

function authRefusal(status: number): string {
  return `the Gemini API answered ${status} to the api_key setting: check that it is a current Gemini API key that may use this model`;
}

/** A failed status: the status, then the message the body carries. The body itself is never shown: a proxy's may repeat the request's headers. */
function httpErrorMessage(status: number, body: string): string {
  if (status === 401 || status === 403) return authRefusal(status);
  const trimmed = body.trim();
  if (trimmed === '') return `${status} status code (no body)`;
  const json = parsed(trimmed);
  if (json.ok) {
    const message = textOf(field(field(json.value, 'error'), 'message')) ?? textOf(field(json.value, 'message'));
    if (message !== undefined) return `${status} ${message}`;
  }
  return `${status} status code (the body is not shown)`;
}

/** A `Retry-After` value (whole seconds, or an HTTP date) as the wait it asks for from `nowMs`, clamped to [1s, 120s]. */
export function vendorWaitMs(value: string, nowMs: number): number | undefined {
  const trimmed = value.trim();
  let ms: number;
  if (/^\+?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(trimmed) && Number.isFinite(Number(trimmed))) {
    ms = Number(trimmed) * 1000;
  } else {
    const at = Date.parse(trimmed);
    if (Number.isNaN(at)) return undefined;
    ms = at - nowMs;
  }
  return Math.min(120_000, Math.max(1_000, Math.round(ms)));
}

/** A reply read for its text and its token counts; a reason the file could not be read whole is a failure that is not retried. */
function answerOf(body: string): Read {
  const json = parsed(body);
  if (!json.ok) return { ok: false, error: { kind: 'connection', message: 'the Gemini API answered with a body that is not JSON', retryable: true } };
  const meta = field(json.value, 'usageMetadata');
  const prompt = countOf(field(meta, 'promptTokenCount'));
  const candidates = countOf(field(meta, 'candidatesTokenCount'));
  const thoughts = countOf(field(meta, 'thoughtsTokenCount')) ?? 0;
  const cached = countOf(field(meta, 'cachedContentTokenCount')) ?? 0;
  // The prompt count includes tokens read from the vendor's cache; they are counted once, at their own price.
  const usage: TokenCounts | undefined =
    prompt === undefined && candidates === undefined ? undefined : { inputTokens: Math.max(0, (prompt ?? 0) - cached), outputTokens: (candidates ?? 0) + thoughts, cacheReadTokens: Math.min(cached, prompt ?? cached) };
  const blocked = textOf(field(field(json.value, 'promptFeedback'), 'blockReason'));
  if (blocked !== undefined) return { ok: false, error: { kind: 'answer', message: `the model refused the file (${blocked})` }, usage };
  const candidate = field(json.value, 'candidates');
  const first = Array.isArray(candidate) ? candidate[0] : undefined;
  const parts = field(field(first, 'content'), 'parts');
  let text = '';
  if (Array.isArray(parts)) {
    for (const part of parts) {
      const piece = textOf(field(part, 'text'));
      if (piece !== undefined && field(part, 'thought') !== true) text += piece;
    }
  }
  const finish = textOf(field(first, 'finishReason'));
  if (finish === undefined && text === '' && prompt === undefined) return { ok: false, error: { kind: 'connection', message: NO_ANSWER, retryable: true } };
  if (first === undefined) return { ok: false, error: { kind: 'answer', message: 'the Gemini API answered no candidate for the file' }, usage };
  if (finish === 'MAX_TOKENS') return { ok: false, error: { kind: 'truncated', message: 'the reply stopped at its token ceiling' }, usage };
  if (finish !== undefined && finish !== 'STOP') {
    const why = textOf(field(first, 'finishMessage'));
    return { ok: false, error: { kind: 'answer', message: `the model stopped on ${finish}${why !== undefined ? ` (${why})` : ''} before the file's text was done` }, usage };
  }
  return { ok: true, reply: { text, usage: usage ?? NO_TOKENS } };
}

// ── Requests ────────────────────────────────────────────────────────────────

function retryable(error: RequestError): boolean {
  switch (error.kind) {
    case 'http':
      return error.status === 408 || error.status === 409 || error.status === 429 || error.status >= 500;
    case 'connection':
      return error.retryable;
    case 'answer':
    case 'truncated':
      return false;
    default: {
      const unhandled: never = error;
      return unhandled;
    }
  }
}

function rateLimited(error: RequestError): boolean {
  return error.kind === 'http' && error.status === 429;
}

/** Why `fetch` threw, as a connection error with a text of the module's own by where it threw; a host's refusal is not retried. */
function connectionError(thrown: unknown, during: { at: 'connecting' | 'reading'; url: string }): RequestError {
  // module-kit's POLICY_REFUSAL_CODE: the host refused a host this module may not reach.
  if (field(thrown, 'code') === 'LF_POLICY_REFUSAL') return { kind: 'connection', message: `the host does not let this module reach ${during.url}`, retryable: false };
  // The call is over, so another try is another request the host refuses; stopping here ends the module's task with the call.
  if (endedByHost(thrown)) return { kind: 'connection', message: CALL_OVER, retryable: false };
  return { kind: 'connection', message: during.at === 'connecting' ? CONNECT_FAILED : CONNECTION_CUT, retryable: true };
}

function addressOf(transport: Transport, model: string): string {
  const name = model.startsWith('models/') || model.startsWith('tunedModels/') ? model : `models/${model}`;
  return `${transport.baseUrl.replace(/\/+$/, '')}/${API_VERSION}/${name}:generateContent`;
}

function bodyOf(request: ReadRequest): string {
  const thinking = /flash/i.test(request.model) ? { thinkingConfig: { thinkingBudget: 0 } } : {};
  return JSON.stringify({
    systemInstruction: { parts: [{ text: request.system }] },
    contents: [{ role: 'user', parts: [{ inlineData: { mimeType: request.file.mimeType, data: request.file.data } }, { text: request.instruction }] }],
    generationConfig: { maxOutputTokens: request.maxTokens, ...thinking },
  });
}

async function requestOnce(transport: Transport, request: { url: string; body: string }): Promise<Read> {
  const { url, body } = request;
  const headers = { 'content-type': 'application/json', 'x-goog-api-key': transport.apiKey, 'user-agent': 'lf-ocr-gemini/0.1.0' };
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timedOut = new Promise<'timed out'>((resolve) => {
    timer = setTimeout(() => resolve('timed out'), transport.requestTimeoutMs);
  });
  const exchange = (async (): Promise<Read> => {
    let reply: FetchedReply;
    try {
      reply = await transport.fetch(url, { method: 'POST', headers, body });
    } catch (thrown) {
      return { ok: false, error: connectionError(thrown, { at: 'connecting', url }) };
    }
    let answered: string;
    try {
      answered = await reply.text();
    } catch (thrown) {
      return { ok: false, error: connectionError(thrown, { at: 'reading', url }) };
    }
    if (reply.status < 200 || reply.status >= 300) {
      const retryAfter = reply.headers.get('retry-after');
      const retryAfterMs = retryAfter === null ? undefined : vendorWaitMs(retryAfter, transport.now());
      return { ok: false, error: { kind: 'http', status: reply.status, message: httpErrorMessage(reply.status, answered), ...(retryAfterMs !== undefined ? { retryAfterMs } : {}) } };
    }
    return answerOf(answered);
  })();
  // An abandoned request runs on until the host's own timeouts end it; its result is dropped.
  exchange.catch(() => undefined);
  try {
    const first = await Promise.race([exchange, timedOut]);
    return first === 'timed out' ? { ok: false, error: { kind: 'connection', message: TIMED_OUT, retryable: true } } : first;
  } finally {
    clearTimeout(timer);
  }
}

/** One request, retried with the backoff. A 429 waits out the provider's `Retry-After` (else `rateLimitWaitMs`) and starts the retries afresh, at most `attempts` times in all.
 *  The usage is the sum over every attempt whose answer carried token counts: each was billed. */
async function requestWithBackoff(transport: Transport, request: { url: string; body: string }): Promise<{ ok: true; reply: ReadReply } | { ok: false; error: RequestError; usage: TokenCounts }> {
  const { backoff } = transport;
  let usage = NO_TOKENS;
  let rateLimits = 1;
  for (;;) {
    let attempt = 1;
    let error: RequestError;
    for (;;) {
      const read = await requestOnce(transport, request);
      if (read.ok) return { ok: true, reply: { text: read.reply.text, usage: added(usage, read.reply.usage) } };
      if (read.usage !== undefined) usage = added(usage, read.usage);
      error = read.error;
      if (rateLimited(error) || !retryable(error) || attempt >= backoff.attempts) break;
      await transport.sleep(backoff.initialDelayMs * backoff.multiple ** (attempt - 1));
      attempt += 1;
    }
    if (!rateLimited(error) || rateLimits >= backoff.attempts) return { ok: false, error, usage };
    await transport.sleep(error.kind === 'http' && error.retryAfterMs !== undefined ? error.retryAfterMs : backoff.rateLimitWaitMs);
    rateLimits += 1;
  }
}

/** One read of a file. A failure's text holds no run of 6 or more characters of the key. */
export async function generate(request: ReadRequest, transport: Transport): Promise<ReadReply> {
  const read = await requestWithBackoff(transport, { url: addressOf(transport, request.model), body: bodyOf(request) });
  if (read.ok) return read.reply;
  const { error, usage } = read;
  if (error.kind === 'truncated') {
    throw new ReadFailure(withoutKey(`${request.model} stopped at the ${request.maxTokens} tokens of the max_output_tokens setting before the file's text was done: a transcription cut short is not returned`, transport.apiKey), usage);
  }
  throw new ReadFailure(withoutKey(error.message, transport.apiKey), usage);
}
