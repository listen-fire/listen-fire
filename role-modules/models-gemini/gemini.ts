// Google's Gemini API with an API key, as listen-fire's TypeScript provider
// calls it (packages/model-providers/providers/gemini.ts, the authority on
// behaviour), with the Google SDK replaced by `fetch`: one streamed
// `streamGenerateContent` request per turn, read whole and reassembled from
// its server sent events; a reply cut off at the output ceiling continued
// where it stopped; a structured answer asked for as one forced function call;
// a failed request retried with the delays of packages/anthropic/behaviour.json
// (the numbers the shared client retries by, whichever vendor it speaks to).
//
// The module keeps no count of requests in flight: it declares its limit in
// its manifest, and the host keeps it around each call.
//
// The key travels in the `x-goog-api-key` header, as the SDK sends it, so no
// address the module builds holds it.
//
// The key reaches no failure's text in whole, masked or partial form that a
// simple rule can catch: a 401 or 403, and a `fetch` that throws, answer a text
// the module wrote, with nothing from the vendor's body or the thrown message;
// every other failure keeps the vendor's own words, from fields read out of its
// answer (never its raw body), with any run of 6 or more characters that also
// appears in the key taken out (`withoutKey`). A key rewritten in some other
// way (reversed, spelled out, split apart) is not caught.

import { endedByHost } from '@listen-fire/module-kit/retry_fetch';

import behaviour from './behaviour.json';

/** A request that has not finished after this long has hung. The SDK sets no time limit of its own; this one only ends a request nothing will answer. */
export const REQUEST_TIMEOUT_MS = 600_000;
const CONTINUE = 'Continue exactly where you left off.';
/** The same text as the Anthropic module's, for the same failure. */
const STREAM_CUT = "the model stream ended before the reply's stop reason";

const CONNECT_FAILED = 'could not connect to the Gemini API';
const CONNECTION_CUT = 'the connection to the Gemini API was cut';
const CALL_OVER = 'the host ended the call this request was made for (the Gemini API)';
const TIMED_OUT = 'the request to the Gemini API timed out';
/** The text of a request the host did not let out, naming where it was going. */
function hostRefused(url: string): string {
  const host = url.replace(/^[a-z][a-z0-9+.-]*:\/\//i, '').split(/[/?#]/)[0];
  return `the host did not let this module reach ${host} (the Gemini API)`;
}
/** The API version the SDK's Gemini Developer API client addresses by default. */
const API_VERSION = 'v1beta';

export const EFFORTS = ['low', 'medium', 'high', 'xhigh'] as const;
export type Effort = (typeof EFFORTS)[number];

export interface TokenCounts {
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
}

/** A structured answer: one function the model is forced to call, its arguments the answer. */
export interface Structured {
  name: string;
  description: string;
  schema: Record<string, unknown>;
}

export interface ChatOptions {
  system: string;
  user: string;
  /** The model as Gemini's wire names it. */
  model: string;
  /** The ceiling of one request. */
  maxTokens: number;
  /** The reasoning depth the caller asked for; a step down lowers it once. */
  effort?: Effort;
  /** Whether the model is one the platform sends an effort to: only then is the effort part of the request. */
  sendsEffort: boolean;
  /** How many times a reply cut off at the ceiling is continued. */
  maxContinuations: number;
}

export interface ChatReply {
  text: string;
  /** Still cut off at the ceiling after the continuations: the text is a fragment. */
  truncated: boolean;
  /** Continuation turns made. */
  continuations: number;
  /** Set when a turn that spent its whole ceiling thinking was asked again one effort lower. */
  steppedDown?: { from: Effort; to: Effort };
  usage: TokenCounts;
}

export interface StructuredReply {
  data: Record<string, unknown>;
  usage: TokenCounts;
}

/** One request's retries (behaviour.json's `retry`). */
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

/** A chat call that failed: the message is the run's failure, and holds no run of 6 or more characters of the key. */
export class ChatFailure extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'ChatFailure';
  }
}

// ── The vendor's finish reasons ─────────────────────────────────────────────

/** Every value of the SDK's `FinishReason`. */
const FINISH_REASONS = [
  'FINISH_REASON_UNSPECIFIED',
  'STOP',
  'MAX_TOKENS',
  'SAFETY',
  'RECITATION',
  'LANGUAGE',
  'OTHER',
  'BLOCKLIST',
  'PROHIBITED_CONTENT',
  'SPII',
  'MALFORMED_FUNCTION_CALL',
  'IMAGE_SAFETY',
  'UNEXPECTED_TOOL_CALL',
  'TOO_MANY_TOOL_CALLS',
  'IMAGE_PROHIBITED_CONTENT',
  'NO_IMAGE',
  'IMAGE_RECITATION',
  'IMAGE_OTHER',
] as const;
type FinishReason = (typeof FINISH_REASONS)[number];

function finishReasonOf(value: unknown): FinishReason | 'unknown' | undefined {
  if (typeof value !== 'string' || value === '') return undefined;
  return FINISH_REASONS.find((reason) => reason === value) ?? 'unknown';
}

/** What a finished turn means for the call (`stopReasonFor` in the provider's file). */
type Ending = 'end_turn' | 'max_tokens' | 'tool_use';

/** The ending of a turn, or the reason it cannot be one. A stop sequence ends a
 *  reply as STOP; every other reason is a reply the call cannot stand behind. */
function endingOf(finish: FinishReason | 'unknown', message: string | undefined): Ending | { failed: string } {
  switch (finish) {
    case 'STOP':
      return 'end_turn';
    case 'MAX_TOKENS':
      return 'max_tokens';
    case 'FINISH_REASON_UNSPECIFIED':
    case 'SAFETY':
    case 'RECITATION':
    case 'LANGUAGE':
    case 'OTHER':
    case 'BLOCKLIST':
    case 'PROHIBITED_CONTENT':
    case 'SPII':
    case 'MALFORMED_FUNCTION_CALL':
    case 'IMAGE_SAFETY':
    case 'UNEXPECTED_TOOL_CALL':
    case 'TOO_MANY_TOOL_CALLS':
    case 'IMAGE_PROHIBITED_CONTENT':
    case 'NO_IMAGE':
    case 'IMAGE_RECITATION':
    case 'IMAGE_OTHER':
      return { failed: `the model stopped with ${finish}${message === undefined ? '' : ` (${message})`}, which is not an answer this call can use` };
    case 'unknown':
      return { failed: 'the model stopped with a reason this module does not know' };
    default: {
      const unhandled: never = finish;
      return unhandled;
    }
  }
}

// ── Reading the vendor's JSON ───────────────────────────────────────────────

function field(value: unknown, name: string): unknown {
  return typeof value === 'object' && value !== null ? Reflect.get(value, name) : undefined;
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined;
}

function count(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : undefined;
}

function parsed(body: string): { ok: true; value: unknown } | { ok: false } {
  try {
    return { ok: true, value: JSON.parse(body) };
  } catch {
    return { ok: false };
  }
}

// ── The reassembled turn ────────────────────────────────────────────────────

interface Call {
  name: string;
  args: unknown;
}

interface Turn {
  /** What the model wrote, thought summaries left out. */
  text: string;
  /** The reply carried reasoning: a thought summary or a thought signature. */
  thought: boolean;
  calls: Call[];
  finish: FinishReason | 'unknown' | undefined;
  finishMessage: string | undefined;
  blockReason: string | undefined;
  usage: TokenCounts | undefined;
  /** A part this module does not carry, by the names of its fields. */
  foreignPart: string | undefined;
  /** Whether any chunk arrived. */
  started: boolean;
}

function emptyTurn(): Turn {
  return { text: '', thought: false, calls: [], finish: undefined, finishMessage: undefined, blockReason: undefined, usage: undefined, foreignPart: undefined, started: false };
}

/** Gemini counts cached content inside `promptTokenCount` and Anthropic does
 *  not; subtracting keeps the cached tokens from being priced twice. Thoughts
 *  are billed as output. Gemini's implicit cache has no write step. Metadata
 *  that holds none of the counts holds nothing to take. */
function usageOf(usage: unknown): TokenCounts | undefined {
  const given = ['promptTokenCount', 'cachedContentTokenCount', 'candidatesTokenCount', 'thoughtsTokenCount'].map((name) => count(field(usage, name)));
  if (given.every((one) => one === undefined)) return undefined;
  const prompt = count(field(usage, 'promptTokenCount')) ?? 0;
  const cached = Math.min(prompt, count(field(usage, 'cachedContentTokenCount')) ?? 0);
  const output = (count(field(usage, 'candidatesTokenCount')) ?? 0) + (count(field(usage, 'thoughtsTokenCount')) ?? 0);
  return { inputTokens: prompt - cached, outputTokens: output, cacheReadTokens: cached, cacheCreationTokens: 0 };
}

/** One chunk of the stream folded into the turn. */
function take(turn: Turn, chunk: unknown): void {
  turn.started = true;
  turn.usage = usageOf(field(chunk, 'usageMetadata')) ?? turn.usage;
  turn.blockReason = text(field(field(chunk, 'promptFeedback'), 'blockReason')) ?? turn.blockReason;
  const candidates = field(chunk, 'candidates');
  const candidate = Array.isArray(candidates) ? candidates[0] : undefined;
  if (candidate === undefined) return;
  turn.finish = finishReasonOf(field(candidate, 'finishReason')) ?? turn.finish;
  turn.finishMessage = text(field(candidate, 'finishMessage')) ?? turn.finishMessage;
  const parts = field(field(candidate, 'content'), 'parts');
  for (const part of Array.isArray(parts) ? parts : []) {
    const signed = text(field(part, 'thoughtSignature')) !== undefined && text(field(part, 'thoughtSignature')) !== '';
    const written = text(field(part, 'text'));
    const call = field(part, 'functionCall');
    if (field(part, 'thought') === true) {
      turn.thought ||= signed || (written ?? '') !== '';
    } else if (typeof call === 'object' && call !== null) {
      turn.thought ||= signed;
      turn.calls.push({ name: text(field(call, 'name')) ?? '', args: field(call, 'args') });
    } else if (written !== undefined) {
      turn.thought ||= signed;
      turn.text += written;
    } else {
      turn.foreignPart ??= typeof part === 'object' && part !== null ? Object.keys(part).join(', ') : 'none';
    }
  }
}

type RequestError =
  | { kind: 'http'; status: number; message: string; retryAfterMs?: number }
  /** The connection, a hung request, or an answer that could not be read. Not retried when the host refused the request. */
  | { kind: 'connection'; message: string; retryable: boolean }
  /** A reply the call cannot use. */
  | { kind: 'stream'; message: string; retryable: boolean };

type Read = { ok: true; turn: Turn } | { ok: false; error: RequestError };

const unreadable = (message: string): Read => ({ ok: false, error: { kind: 'connection', message, retryable: true } });

function authRefusal(status: number): string {
  return `the Gemini API answered ${status} to the api_key setting: check that it is a current Gemini API key that may use this model`;
}

/** An `error` the vendor sent in place of a chunk, as the SDK's `ApiError` for a code in 400 to 599. */
function errorEventOf(value: unknown): RequestError | undefined {
  const error = field(value, 'error');
  const code = count(field(error, 'code'));
  if (code === undefined || code < 400 || code >= 600) return undefined;
  const message = text(field(error, 'message'));
  if (code === 401 || code === 403) return { kind: 'http', status: code, message: authRefusal(code) };
  return { kind: 'http', status: code, message: message === undefined ? `${code} status code (no message)` : `${code} ${message}` };
}

/** The payloads of a reply: its server sent events, or, from an endpoint that
 *  ignores `alt=sse`, the JSON it answers whole (an object, or an array of chunks). */
function payloadsOf(body: string): unknown[] | 'not json' {
  const whole = parsed(body.trim());
  if (whole.ok && typeof whole.value === 'object' && whole.value !== null) return Array.isArray(whole.value) ? whole.value : [whole.value];
  const events: unknown[] = [];
  for (const event of body.replace(/\r\n|\r/g, '\n').split('\n\n')) {
    const data = event
      .split('\n')
      .filter((line) => line.startsWith('data:'))
      .map((line) => line.slice('data:'.length).trimStart())
      .join('\n');
    if (data === '') continue;
    const json = parsed(data);
    if (!json.ok) return 'not json';
    events.push(json.value);
  }
  return events;
}

function turnOf(body: string): Read {
  const payloads = payloadsOf(body);
  if (payloads === 'not json') return unreadable('the model stream carried an event that is not JSON');
  const turn = emptyTurn();
  for (const payload of payloads) {
    const error = errorEventOf(payload);
    if (error !== undefined) return { ok: false, error };
    take(turn, payload);
  }
  return { ok: true, turn };
}

/** A failed status as the SDK's `ApiError` words it: the status, then the
 *  message the body carries. The body itself is never shown: a proxy's or a
 *  fake's may repeat the request's headers. A 401 or 403 is a text of the
 *  module's own, with nothing from the body (or from the vendor's message). */
function httpErrorMessage(status: number, body: string): string {
  if (status === 401 || status === 403) return authRefusal(status);
  const trimmed = body.trim();
  if (trimmed === '') return `${status} status code (no body)`;
  const json = parsed(trimmed);
  if (json.ok) {
    const message = text(field(field(json.value, 'error'), 'message')) ?? text(field(json.value, 'message'));
    if (message !== undefined) return `${status} ${message}`;
  }
  return `${status} status code (the body is not shown)`;
}

/** A `Retry-After` value (whole seconds, or an HTTP date) as the wait it asks
 *  for from `nowMs`, clamped to [1s, 120s] (the Anthropic module's `vendorWaitMs`). */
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

// ── Requests ────────────────────────────────────────────────────────────────

/** The statuses worth asking again for; any other failed status is the call's. */
function retryable(error: RequestError): boolean {
  switch (error.kind) {
    case 'http':
      return error.status === 408 || error.status === 409 || error.status === 429 || error.status >= 500;
    case 'connection':
    case 'stream':
      return error.retryable;
    default: {
      const unhandled: never = error;
      return unhandled;
    }
  }
}

function rateLimited(error: RequestError): boolean {
  return error.kind === 'http' && error.status === 429;
}

/** Why `fetch` threw, as a connection error with a text of the module's own by
 *  where it threw; a host's refusal is not retried. */
function connectionError(thrown: unknown, during: { at: 'connecting' | 'reading'; url: string }): RequestError {
  // module-kit's POLICY_REFUSAL_CODE: the host refused a host this module may not reach.
  if (field(thrown, 'code') === 'LF_POLICY_REFUSAL') return { kind: 'connection', message: hostRefused(during.url), retryable: false };
  // The call is over, so another try is another request the host refuses; stopping here ends the module's task with the call.
  if (endedByHost(thrown)) return { kind: 'connection', message: CALL_OVER, retryable: false };
  return { kind: 'connection', message: during.at === 'connecting' ? CONNECT_FAILED : CONNECTION_CUT, retryable: true };
}

/** The SDK's own address for a model: a name without `models/` is a model of the API. */
function addressOf(transport: Transport, model: string): string {
  const name = model.startsWith('models/') || model.startsWith('tunedModels/') ? model : `models/${model}`;
  return `${transport.baseUrl.replace(/\/+$/, '')}/${API_VERSION}/${name}:streamGenerateContent?alt=sse`;
}

async function requestOnce(transport: Transport, request: { model: string; body: string }): Promise<Read> {
  const { model, body } = request;
  const url = addressOf(transport, model);
  const headers = {
    'content-type': 'application/json',
    accept: 'text/event-stream',
    'x-goog-api-key': transport.apiKey,
    'user-agent': 'lf-models-gemini/0.1.0',
  };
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
    return turnOf(answered);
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

/** One request, retried with the backoff. A 429 waits out the provider's
 *  `Retry-After` (else `rateLimitWaitMs`) and starts the retries afresh, at
 *  most `attempts` times in all. */
async function requestWithBackoff(transport: Transport, request: { model: string; body: string }): Promise<Read> {
  const { backoff } = transport;
  let rateLimits = 1;
  for (;;) {
    let attempt = 1;
    let error: RequestError;
    for (;;) {
      const read = await requestOnce(transport, request);
      if (read.ok) return read;
      error = read.error;
      if (rateLimited(error) || !retryable(error) || attempt >= backoff.attempts) break;
      await transport.sleep(backoff.initialDelayMs * backoff.multiple ** (attempt - 1));
      attempt += 1;
    }
    if (!rateLimited(error) || rateLimits >= backoff.attempts) return { ok: false, error };
    await transport.sleep(error.kind === 'http' && error.retryAfterMs !== undefined ? error.retryAfterMs : backoff.rateLimitWaitMs);
    rateLimits += 1;
  }
}

const KEY_MARK = '[the api_key setting]';
/** The shortest run of the key that is taken out wherever it appears. */
const KEY_RUN = 6;

/** The most of a message shown, and what ends one that was cut there. */
const MOST_SHOWN = 2_000;
const CUT_MARK = '… (cut at 2,000 characters)';

/** `words` with every run of 6 or more characters that also appears in the key
 *  taken out (each stretch of such runs becomes one mark). That covers the key
 *  whole, a masked copy that keeps its first characters, and a piece of it. A
 *  key shorter than 6 characters is taken out only where it appears whole. */
export function withoutKey(whole: string, apiKey: string): string {
  // A vendor's body may run to megabytes; no message needs more than this, and nothing past it is scanned.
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

/** A failure of the call, its text with the key's runs taken out. */
function failed(words: string, apiKey: string): ChatFailure {
  return new ChatFailure(withoutKey(words, apiKey));
}

// ── A finished turn ─────────────────────────────────────────────────────────

interface Finished {
  ending: Ending;
  usage: TokenCounts;
}

/** A turn that carried a usable ending, or the failure its absence is. */
type Settled = { ok: true; finished: Finished } | { ok: false; error: RequestError };

const NO_ANSWER = 'the model stream carried no answer and no usage';

function settle(turn: Turn): Settled {
  if (turn.blockReason !== undefined) return { ok: false, error: { kind: 'stream', message: `the model refused the prompt (${turn.blockReason})`, retryable: false } };
  if (turn.foreignPart !== undefined) return { ok: false, error: { kind: 'stream', message: `the model replied with a part this module does not carry (fields: ${turn.foreignPart})`, retryable: false } };
  // The provider takes any reply that holds a function call for a tool use, whatever it finished on.
  const usage = turn.usage ?? { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 };
  if (turn.calls.length > 0) return { ok: true, finished: { ending: 'tool_use', usage } };
  if (turn.finish === undefined) return { ok: false, error: { kind: 'connection', message: STREAM_CUT, retryable: true } };
  const ending = endingOf(turn.finish, turn.finishMessage);
  if (typeof ending === 'object') return { ok: false, error: { kind: 'stream', message: ending.failed, retryable: false } };
  // A reply with an answer and no counts was paid for: it keeps its answer. One with neither is no
  // reply at all, and is asked again.
  if (turn.usage === undefined && turn.text === '') return { ok: false, error: { kind: 'connection', message: NO_ANSWER, retryable: true } };
  return { ok: true, finished: { ending, usage } };
}

/** One request, retried, whose answer is a settled turn; a failure is the call's, with no key in it. */
async function oneTurn(transport: Transport, request: { model: string; body: Record<string, unknown> }): Promise<{ turn: Turn; finished: Finished }> {
  const body = JSON.stringify(request.body);
  const { backoff } = transport;
  for (let attempt = 1; ; attempt += 1) {
    const read = await requestWithBackoff(transport, { model: request.model, body });
    if (!read.ok) throw failed(read.error.message, transport.apiKey);
    const outcome = settle(read.turn);
    if (outcome.ok) return { turn: read.turn, finished: outcome.finished };
    // A turn that arrives unsettled (a cut stream) is retried as a connection error is.
    if (!retryable(outcome.error) || attempt >= backoff.attempts) throw failed(outcome.error.message, transport.apiKey);
    await transport.sleep(backoff.initialDelayMs * backoff.multiple ** (attempt - 1));
  }
}

function addUsage(total: TokenCounts, more: TokenCounts): void {
  total.inputTokens += more.inputTokens;
  total.outputTokens += more.outputTokens;
  total.cacheReadTokens += more.cacheReadTokens;
  total.cacheCreationTokens += more.cacheCreationTokens;
}

// ── The request ─────────────────────────────────────────────────────────────

interface Content {
  role: 'user' | 'model';
  parts: Array<{ text: string }>;
}

function contentsFor(user: string): Content[] {
  return [{ role: 'user', parts: [{ text: user }] }];
}

/** An empty system text has no use, and a caller with only a user turn has nothing to put there. */
function systemFor(system: string): { systemInstruction: { parts: Array<{ text: string }> } } | Record<string, never> {
  return system === '' ? {} : { systemInstruction: { parts: [{ text: system }] } };
}

/** Gemini's thinking levels have no `xhigh`: it and `high` are the top one. */
function thinkingLevelOf(effort: Effort): 'LOW' | 'MEDIUM' | 'HIGH' {
  switch (effort) {
    case 'low':
      return 'LOW';
    case 'medium':
      return 'MEDIUM';
    case 'high':
    case 'xhigh':
      return 'HIGH';
    default: {
      const unhandled: never = effort;
      return unhandled;
    }
  }
}

/** The thinking the request asks for (`thinkingConfigFor`). An effort sets a
 *  level and asks for the thought summaries. With none, thinking is switched
 *  off where the model lets it be: a Flash model takes a budget of 0, a Pro
 *  model cannot be told not to think and is left at its own default. */
function thinkingConfigOf(options: { model: string; effort: Effort | undefined }): Record<string, unknown> | undefined {
  if (options.effort !== undefined) return { thinkingLevel: thinkingLevelOf(options.effort), includeThoughts: true };
  return /flash/i.test(options.model) ? { thinkingBudget: 0 } : undefined;
}

function requestBody(options: { model: string; maxTokens: number; effort: Effort | undefined; system: string; contents: Content[]; more?: Record<string, unknown> }): Record<string, unknown> {
  const thinkingConfig = thinkingConfigOf(options);
  return {
    contents: options.contents,
    ...systemFor(options.system),
    ...options.more,
    generationConfig: { maxOutputTokens: options.maxTokens, ...(thinkingConfig !== undefined ? { thinkingConfig } : {}) },
  };
}

/** One rung down the reasoning ladder (`effortBelow`). */
function effortBelow(effort: Effort | undefined): Effort | undefined {
  switch (effort) {
    case 'xhigh':
      return 'high';
    case 'high':
      return 'medium';
    case 'medium':
      return 'low';
    case 'low':
    case undefined:
      return undefined;
    default: {
      const unhandled: never = effort;
      return unhandled;
    }
  }
}

// ── A chat call ─────────────────────────────────────────────────────────────

/** The turns of one call, continued where the ceiling cut a reply off, and asked again one effort lower once when the whole ceiling went on thinking (`anthropicChatDetailed`'s loop). */
export async function chatDetailed(options: ChatOptions, transport: Transport): Promise<ChatReply> {
  const contents = contentsFor(options.user);
  let accumulated = '';
  const usage: TokenCounts = { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 };
  let cut = false;
  let continuations = 0;
  let currentEffort = options.effort;
  let steppedDown: ChatReply['steppedDown'];
  for (;;) {
    const { turn, finished } = await oneTurn(transport, {
      model: options.model,
      body: requestBody({ model: options.model, maxTokens: options.maxTokens, effort: options.sendsEffort ? currentEffort : undefined, system: options.system, contents }),
    });
    accumulated += turn.text;
    addUsage(usage, finished.usage);
    cut = finished.ending === 'max_tokens';
    if (!cut) break;
    if (turn.text === '') {
      // Truncated before any text: a continuation would push an empty model
      // turn. If the whole ceiling went on thinking the question can be asked
      // again less deeply, once.
      const from = turn.thought && steppedDown === undefined ? currentEffort : undefined;
      const lower = effortBelow(from);
      if (from === undefined || lower === undefined) break;
      steppedDown = { from, to: lower };
      currentEffort = lower;
      continue;
    }
    if (continuations === options.maxContinuations) break;
    continuations += 1;
    contents.push({ role: 'model', parts: [{ text: turn.text }] }, { role: 'user', parts: [{ text: CONTINUE }] });
  }
  return { text: accumulated, truncated: cut, continuations, ...(steppedDown !== undefined ? { steppedDown } : {}), usage };
}

/** Gemini ignores a schema it cannot honour rather than refusing it, so a
 *  schema whose `$defs` refer back to themselves is refused here
 *  (`assertSchemaIsNotRecursive`): a plain `$ref` is not enough, since a
 *  reused subschema is named the same way. */
function isRecursive(schema: unknown): boolean {
  const defs = field(schema, '$defs');
  if (typeof defs !== 'object' || defs === null || Array.isArray(defs)) return false;
  const refsWithin = (node: unknown, found: Set<string>): Set<string> => {
    if (Array.isArray(node)) {
      for (const item of node) refsWithin(item, found);
      return found;
    }
    if (typeof node !== 'object' || node === null) return found;
    for (const [key, value] of Object.entries(node)) {
      const target = key === '$ref' && typeof value === 'string' ? /^#\/\$defs\/(.+)$/.exec(value) : null;
      if (target !== null) found.add(target[1]);
      else refsWithin(value, found);
    }
    return found;
  };
  const edges = new Map(Object.entries(defs).map(([name, def]) => [name, refsWithin(def, new Set())]));
  const visiting = new Set<string>();
  const settled = new Set<string>();
  const reachesItself = (from: string): boolean => {
    if (visiting.has(from)) return true;
    if (settled.has(from)) return false;
    visiting.add(from);
    for (const next of edges.get(from) ?? []) if (reachesItself(next)) return true;
    visiting.delete(from);
    settled.add(from);
    return false;
  };
  return [...edges.keys()].some(reachesItself);
}

/** A structured answer: one request, the function forced, its arguments the data. */
export async function chatStructured(options: Omit<ChatOptions, 'maxContinuations' | 'effort' | 'sendsEffort'> & { structured: Structured }, transport: Transport): Promise<StructuredReply> {
  const { structured } = options;
  if (isRecursive(structured.schema)) {
    throw failed(`the schema for "${structured.name}" is recursive, and Gemini does not support fully recursive schemas: it would ignore the schema rather than refuse it. Flatten the schema`, transport.apiKey);
  }
  const { turn, finished } = await oneTurn(transport, {
    model: options.model,
    body: requestBody({
      model: options.model,
      maxTokens: options.maxTokens,
      effort: undefined,
      system: options.system,
      contents: contentsFor(options.user),
      more: {
        tools: [{ functionDeclarations: [{ name: structured.name, description: structured.description, parametersJsonSchema: structured.schema }] }],
        toolConfig: { functionCallingConfig: { mode: 'ANY', allowedFunctionNames: [structured.name] } },
      },
    }),
  });
  // A call severed at the ceiling is whatever the model had written when the room ran out, not a value it chose to finish on.
  if (finished.ending === 'max_tokens') {
    throw failed(`the model's "${structured.name}" function call was truncated at the output ceiling: its arguments are incomplete and cannot be trusted`, transport.apiKey);
  }
  const call = turn.calls.find((one) => one.name === structured.name);
  if (call === undefined) {
    const seen = [...(turn.text === '' ? [] : ['text']), ...turn.calls.map(() => 'tool_use')].join(', ') || 'none';
    throw failed(`the model did not call the "${structured.name}" function (finish: ${finished.ending}, content blocks: ${seen})`, transport.apiKey);
  }
  // A call with no arguments is the empty object, as the SDK's `args ?? {}`.
  const value = call.args ?? {};
  if (typeof value !== 'object' || Array.isArray(value)) {
    throw failed(`the model's "${structured.name}" function call carries arguments that are not a JSON object`, transport.apiKey);
  }
  const data: Record<string, unknown> = Object.fromEntries(Object.entries(value));
  return { data, usage: finished.usage };
}
