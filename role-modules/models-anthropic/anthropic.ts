// The Anthropic Messages API, as the models module calls it: one streamed
// request per turn, read whole and reassembled from its server sent events; a
// reply cut off at the output ceiling continued where it stopped; a reply that
// spent the whole ceiling thinking asked again one effort lower; a failed
// request retried with the delays of packages/anthropic/behaviour.json.
//
// The module keeps no count of requests in flight: it declares its limit in
// its manifest, and the host keeps it around each call.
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

const API_VERSION = '2023-06-01';
/** A request that has not finished after this long has hung (the SDK's own default timeout). */
export const REQUEST_TIMEOUT_MS = 600_000;
const CONTINUE = 'Continue exactly where you left off.';
const STREAM_CUT = "the model stream ended before the reply's stop reason";

const CONNECT_FAILED = 'could not connect to the Anthropic API';
const CONNECTION_CUT = 'the connection to the Anthropic API was cut';
const CALL_OVER = 'the host ended the call this request was made for (the Anthropic API)';
const TIMED_OUT = 'the request to the Anthropic API timed out';
/** The text of a request the host did not let out, naming where it was going. */
function hostRefused(url: string): string {
  const host = url.replace(/^[a-z][a-z0-9+.-]*:\/\//i, '').split(/[/?#]/)[0];
  return `the host did not let this module reach ${host} (the Anthropic API)`;
}

export const EFFORTS = ['low', 'medium', 'high', 'xhigh'] as const;
export type Effort = (typeof EFFORTS)[number];

export interface UserBlock {
  text: string;
  cacheBreakpoint?: boolean;
}

export interface ChatOptions {
  system: string;
  /** The user turn: one text, or blocks whose cache marks are sent on. */
  user: string | readonly UserBlock[];
  /** The model as the provider's wire names it. */
  model: string;
  /** The ceiling of one request. */
  maxTokens: number;
  effort?: Effort;
  /** How many times a reply cut off at the ceiling is continued. */
  maxContinuations: number;
}

export interface TokenCounts {
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
}

export interface ChatReply {
  text: string;
  /** Still cut off at the ceiling after the continuations: the text is a fragment. */
  truncated: boolean;
  /** Continuation turns made. */
  continuations: number;
  /** The depth the last turn ran at. */
  effort?: Effort;
  steppedDown?: { from: Effort; to: Effort };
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
  /** The API root: https://api.anthropic.com, or the host's override (a proxy, a test fake). */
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

// ── The vendor's stop reasons ───────────────────────────────────────────────

const STOP_REASONS = ['end_turn', 'max_tokens', 'stop_sequence', 'tool_use', 'pause_turn', 'refusal', 'model_context_window_exceeded'] as const;
type StopReason = (typeof STOP_REASONS)[number];

function stopReasonOf(value: unknown): StopReason | 'unknown' | undefined {
  if (typeof value !== 'string') return undefined;
  return STOP_REASONS.find((reason) => reason === value) ?? 'unknown';
}

/** Whether a turn ended because the output ceiling cut it off. */
function cutOff(reason: StopReason | 'unknown' | undefined): boolean {
  switch (reason) {
    case 'max_tokens':
      return true;
    case 'end_turn':
    case 'stop_sequence':
    case 'tool_use':
    case 'pause_turn':
    case 'refusal':
    case 'model_context_window_exceeded':
    case 'unknown':
    case undefined:
      return false;
    default: {
      const unhandled: never = reason;
      return unhandled;
    }
  }
}

// ── Effort ──────────────────────────────────────────────────────────────────

/** One rung down the reasoning ladder (`effort_below`). */
function effortBelow(effort: Effort): Effort | undefined {
  switch (effort) {
    case 'xhigh':
      return 'high';
    case 'high':
      return 'medium';
    case 'medium':
      return 'low';
    case 'low':
      return undefined;
    default: {
      const unhandled: never = effort;
      return unhandled;
    }
  }
}

/** Models that read `output_config: { effort }` and think adaptively (`uses_adaptive_thinking`). */
function usesAdaptiveThinking(model: string): boolean {
  return ['claude-opus', 'claude-sonnet-5', 'claude-fable', 'claude-mythos'].some((prefix) => model.startsWith(prefix));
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

// ── The reassembled message ─────────────────────────────────────────────────

interface Message {
  /** Each content block's type and text, in order (empty text for a block that carries none). */
  blocks: Array<{ type: string; text: string }>;
  stopReason: StopReason | 'unknown' | undefined;
  usage: TokenCounts;
}

function emptyMessage(): Message {
  return { blocks: [], stopReason: undefined, usage: { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 } };
}

function textOf(message: Message): string {
  return message.blocks
    .filter((block) => block.type === 'text')
    .map((block) => block.text)
    .join('');
}

/** Each count the vendor gave replaces the one held (`take_usage`). */
function takeUsage(message: Message, usage: unknown): void {
  const read: Array<[keyof TokenCounts, string]> = [
    ['inputTokens', 'input_tokens'],
    ['outputTokens', 'output_tokens'],
    ['cacheReadTokens', 'cache_read_input_tokens'],
    ['cacheCreationTokens', 'cache_creation_input_tokens'],
  ];
  for (const [ours, theirs] of read) {
    const n = count(field(usage, theirs));
    if (n !== undefined) message.usage[ours] = n;
  }
}

type RequestError =
  | { kind: 'http'; status: number; message: string; retryAfterMs?: number }
  /** The connection, a hung request, or an answer that could not be read. Not retried when the host refused the request. */
  | { kind: 'connection'; message: string; retryable: boolean }
  /** An `error` event in the stream. */
  | { kind: 'stream'; message: string; retryable: boolean };

type Read = { ok: true; message: Message } | { ok: false; error: RequestError };

const unreadable = (message: string): Read => ({ ok: false, error: { kind: 'connection', message, retryable: true } });

/** A non-streamed answer, for an endpoint that ignores `stream`. */
function messageOfJson(body: string): Read {
  const json = parsed(body);
  if (!json.ok) return unreadable('the model endpoint answered a body that is not JSON');
  const message = emptyMessage();
  const content = field(json.value, 'content');
  for (const block of Array.isArray(content) ? content : []) {
    message.blocks.push({ type: text(field(block, 'type')) ?? '', text: text(field(block, 'text')) ?? '' });
  }
  message.stopReason = stopReasonOf(field(json.value, 'stop_reason'));
  takeUsage(message, field(json.value, 'usage'));
  return { ok: true, message };
}

/** The server sent events of a streamed message. */
function messageOfStream(body: string): Read {
  const message = emptyMessage();
  let started = false;
  for (const event of body.replace(/\r\n/g, '\n').split('\n\n')) {
    const data = event
      .split('\n')
      .filter((line) => line.startsWith('data:'))
      .map((line) => line.slice('data:'.length).trimStart())
      .join('\n');
    if (data === '') continue;
    const json = parsed(data);
    if (!json.ok) return unreadable('the model stream carried an event that is not JSON');
    const value = json.value;
    switch (text(field(value, 'type'))) {
      case 'message_start':
        started = true;
        takeUsage(message, field(field(value, 'message'), 'usage'));
        break;
      case 'content_block_start': {
        const block = field(value, 'content_block');
        message.blocks.push({ type: text(field(block, 'type')) ?? '', text: text(field(block, 'text')) ?? '' });
        break;
      }
      case 'content_block_delta': {
        const delta = field(value, 'delta');
        const more = text(field(delta, 'text'));
        const block = message.blocks[count(field(value, 'index')) ?? 0];
        if (text(field(delta, 'type')) === 'text_delta' && more !== undefined && block !== undefined) block.text += more;
        break;
      }
      case 'message_delta': {
        const reason = stopReasonOf(field(field(value, 'delta'), 'stop_reason'));
        if (reason !== undefined) message.stopReason = reason;
        takeUsage(message, field(value, 'usage'));
        break;
      }
      case 'error': {
        const error = field(value, 'error');
        const kind = text(field(error, 'type')) ?? '';
        // The vendor's types for a 401 and a 403: the same text as that status, with nothing of its message.
        const refusedKey = kind === 'authentication_error' ? 401 : kind === 'permission_error' ? 403 : undefined;
        if (refusedKey !== undefined) return { ok: false, error: { kind: 'stream', message: authRefusal(refusedKey), retryable: false } };
        const words = text(field(error, 'message')) ?? `the model stream reported an error${kind === '' ? '' : ` of type ${kind}`}`;
        return { ok: false, error: { kind: 'stream', message: words, retryable: kind === 'overloaded_error' || kind === 'api_error' } };
      }
      default:
        break;
    }
  }
  if (!started) return unreadable('stream ended without producing a Message with role=assistant');
  // A connection cut after the reply began: what arrived is a fragment that
  // would otherwise come back short and not marked truncated.
  if (message.stopReason === undefined) return unreadable(STREAM_CUT);
  return { ok: true, message };
}

function authRefusal(status: 401 | 403): string {
  return `the Anthropic API answered ${status} to the api_key setting: check that it is a current Anthropic API key that may use this model`;
}

/** A failed status as the SDK's `APIError` words it: the status, then the
 *  message the body carries. The body itself is never shown: a proxy's or a
 *  fake's may repeat the request's headers. A 401 or 403 is a text of the
 *  module's own, with nothing from the body: that answer is the one that
 *  repeats a key. */
function httpErrorMessage(status: number, body: string): string {
  if (status === 401 || status === 403) return authRefusal(status);
  const trimmed = body.trim();
  if (trimmed === '') return `${status} status code (no body)`;
  const json = parsed(trimmed);
  if (json.ok) {
    const top = text(field(json.value, 'message'));
    if (top !== undefined) return `${status} ${top}`;
    const error = field(json.value, 'error');
    const message = text(field(error, 'message'));
    const kind = text(field(error, 'type'));
    if (message !== undefined) return kind === undefined ? `${status} ${message}` : `${status} ${kind}: ${message}`;
  }
  return `${status} status code (the body is not shown)`;
}

/** A `Retry-After` value (whole seconds, or an HTTP date) as the wait it asks
 *  for from `nowMs`, clamped to [1s, 120s] (`vendor_wait`). */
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

async function requestOnce(transport: Transport, body: string): Promise<Read> {
  const url = `${transport.baseUrl.replace(/\/+$/, '')}/v1/messages`;
  const headers = {
    'content-type': 'application/json',
    accept: 'application/json',
    'x-api-key': transport.apiKey,
    'anthropic-version': API_VERSION,
    'user-agent': 'lf-models-anthropic/0.1.0',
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
    return (reply.headers.get('content-type') ?? '').startsWith('application/json') ? messageOfJson(answered) : messageOfStream(answered);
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
async function requestWithBackoff(transport: Transport, body: string): Promise<Read> {
  const { backoff } = transport;
  let rateLimits = 1;
  for (;;) {
    let attempt = 1;
    let error: RequestError;
    for (;;) {
      const read = await requestOnce(transport, body);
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

// ── A chat call ─────────────────────────────────────────────────────────────

function firstTurn(user: ChatOptions['user']): unknown {
  if (typeof user === 'string') return user;
  return user.map((block) => ({ type: 'text', text: block.text, ...(block.cacheBreakpoint === true ? { cache_control: { type: 'ephemeral' } } : {}) }));
}

/** `chat_detailed`: the turns of one call, continued and stepped down. */
export async function chatDetailed(options: ChatOptions, transport: Transport): Promise<ChatReply> {
  // An empty system text block is a 400 at the API.
  const system = options.system === '' ? undefined : [{ type: 'text', text: options.system, cache_control: { type: 'ephemeral' } }];
  const messages: unknown[] = [{ role: 'user', content: firstTurn(options.user) }];
  let currentEffort = options.effort;
  let accumulated = '';
  const usage: TokenCounts = { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 };
  let stopReason: StopReason | 'unknown' | undefined;
  let steppedDown: ChatReply['steppedDown'];
  let turn = 0;
  for (;;) {
    const thinking = currentEffort !== undefined && usesAdaptiveThinking(options.model);
    const body = {
      model: options.model,
      max_tokens: options.maxTokens,
      ...(system !== undefined ? { system } : {}),
      messages,
      ...(thinking ? { thinking: { type: 'adaptive' }, output_config: { effort: currentEffort } } : {}),
      stream: true,
    };
    const read = await requestWithBackoff(transport, JSON.stringify(body));
    if (!read.ok) throw failed(read.error.message, transport.apiKey);
    const { message } = read;
    const turnText = textOf(message);
    accumulated += turnText;
    usage.inputTokens += message.usage.inputTokens;
    usage.outputTokens += message.usage.outputTokens;
    usage.cacheReadTokens += message.usage.cacheReadTokens;
    usage.cacheCreationTokens += message.usage.cacheCreationTokens;
    stopReason = message.stopReason;
    if (!cutOff(stopReason)) break;
    // Truncated before any text: the whole ceiling went on thinking. Ask
    // again less deeply, once; a continuation would push an empty assistant
    // turn, which the API rejects.
    if (turnText === '') {
      const thinkingOnly = message.blocks.length > 0 && message.blocks.every((block) => block.type === 'thinking');
      const from = thinkingOnly && steppedDown === undefined ? currentEffort : undefined;
      const lower = from === undefined ? undefined : effortBelow(from);
      if (from === undefined || lower === undefined) break;
      steppedDown = { from, to: lower };
      currentEffort = lower;
      continue;
    }
    if (turn === options.maxContinuations) break;
    turn += 1;
    messages.push({ role: 'assistant', content: turnText }, { role: 'user', content: CONTINUE });
  }
  return {
    text: accumulated,
    truncated: cutOff(stopReason),
    continuations: turn,
    ...(currentEffort !== undefined ? { effort: currentEffort } : {}),
    ...(steppedDown !== undefined ? { steppedDown } : {}),
    usage,
  };
}
