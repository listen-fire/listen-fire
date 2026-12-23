// OpenAI's Chat Completions API as listen-fire's TypeScript provider calls it
// (packages/model-providers/providers/openai.ts, the authority on behaviour),
// with the OpenAI SDK replaced by `fetch`: one streamed request per turn, read
// whole and reassembled from its server sent events; a reply cut off at the
// output ceiling continued where it stopped; a structured answer asked for as
// one forced function call; a failed request retried with the delays of
// packages/anthropic/behaviour.json (the numbers the shared client retries by,
// whichever vendor it speaks to).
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

/** A request that has not finished after this long has hung (the SDK's own default timeout). */
export const REQUEST_TIMEOUT_MS = 600_000;
const CONTINUE = 'Continue exactly where you left off.';
/** The same text as the Anthropic module's, for the same failure. */
const STREAM_CUT = "the model stream ended before the reply's stop reason";

const CONNECT_FAILED = 'could not connect to the OpenAI API';
const CONNECTION_CUT = 'the connection to the OpenAI API was cut';
const CALL_OVER = 'the host ended the call this request was made for (the OpenAI API)';
const TIMED_OUT = 'the request to the OpenAI API timed out';
/** The text of a request the host did not let out, naming where it was going. */
function hostRefused(url: string): string {
  const host = url.replace(/^[a-z][a-z0-9+.-]*:\/\//i, '').split(/[/?#]/)[0];
  return `the host did not let this module reach ${host} (the OpenAI API)`;
}

export const EFFORTS = ['low', 'medium', 'high', 'xhigh'] as const;
export type Effort = (typeof EFFORTS)[number];

/** OpenAI's own ladder, which stops at `high`. */
export type ReasoningEffort = 'low' | 'medium' | 'high';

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
  /** The model as OpenAI's wire names it. */
  model: string;
  /** The ceiling of one request. */
  maxTokens: number;
  reasoningEffort?: ReasoningEffort;
  /** How many times a reply cut off at the ceiling is continued. */
  maxContinuations: number;
}

export interface ChatReply {
  text: string;
  /** Still cut off at the ceiling after the continuations: the text is a fragment. */
  truncated: boolean;
  /** Continuation turns made. */
  continuations: number;
  /** The vendor refused `reasoning_effort` for this model: the call was asked again without it, and its turns after that sent none. */
  effortDropped?: true;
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
  /** The API root, `/v1` included as the SDK's base URL has it: https://api.openai.com/v1, or the host's override (a proxy, a test fake). */
  baseUrl: string;
  apiKey: string;
  backoff: Backoff;
  sleep(ms: number): Promise<void>;
  requestTimeoutMs: number;
  now(): number;
}

/** A chat call that failed: the message is the run's failure, and holds no run of 6 or more characters of the key. */
export class ChatFailure extends Error {
  /** The request field a 400 named as the one it refused (the error's `param`), compared as a field, never searched for in its message. */
  refusedParam: string | undefined;

  constructor(message: string) {
    super(message);
    this.name = 'ChatFailure';
  }
}

// ── The vendor's finish reasons ─────────────────────────────────────────────

const FINISH_REASONS = ['stop', 'length', 'tool_calls', 'content_filter', 'function_call'] as const;
type FinishReason = (typeof FINISH_REASONS)[number];

function finishReasonOf(value: unknown): FinishReason | 'unknown' | undefined {
  if (typeof value !== 'string') return undefined;
  return FINISH_REASONS.find((reason) => reason === value) ?? 'unknown';
}

/** What a finished turn means for the call (`stopReason` in the provider's file). */
type Ending = 'end_turn' | 'max_tokens' | 'tool_use';

/** The ending of a turn, or the reason it cannot be one; a forced function call
 *  is answered with `stop`, so the calls are what say a tool is waiting. */
function endingOf(finish: FinishReason | 'unknown', hasToolCalls: boolean): Ending | { failed: string } {
  switch (finish) {
    case 'stop':
      return hasToolCalls ? 'tool_use' : 'end_turn';
    case 'length':
      return 'max_tokens';
    case 'tool_calls':
      return 'tool_use';
    case 'content_filter':
    case 'function_call':
      return { failed: `the model finished with "${finish}", which this module cannot continue from` };
    case 'unknown':
      return { failed: 'the model finished with a reason this module does not know' };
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

interface PartialCall {
  name: string;
  arguments: string;
}

interface Turn {
  text: string;
  refusal: string;
  finish: FinishReason | 'unknown' | undefined;
  calls: Map<number, PartialCall>;
  usage: TokenCounts | undefined;
  /** Whether any chunk arrived. */
  started: boolean;
}

function emptyTurn(): Turn {
  return { text: '', refusal: '', finish: undefined, calls: new Map(), usage: undefined, started: false };
}

/** OpenAI's prompt count includes what was read from its cache and Anthropic's
 *  does not; subtracting keeps the cached tokens from being priced twice. OpenAI
 *  charges nothing to write its cache. A usage object that gives neither the
 *  prompt nor the completion count holds nothing to take. */
function usageOf(usage: unknown): TokenCounts | undefined {
  const prompt = count(field(usage, 'prompt_tokens'));
  const completion = count(field(usage, 'completion_tokens'));
  if (prompt === undefined && completion === undefined) return undefined;
  const cached = Math.min(prompt ?? 0, count(field(field(usage, 'prompt_tokens_details'), 'cached_tokens')) ?? 0);
  return { inputTokens: (prompt ?? 0) - cached, outputTokens: completion ?? 0, cacheReadTokens: cached, cacheCreationTokens: 0 };
}

/** One chunk (or one non streamed `message`) folded into the turn. */
function take(turn: Turn, chunk: { choices: unknown; usage: unknown }): void {
  const { choices, usage } = chunk;
  const counted = usageOf(usage);
  if (counted !== undefined) turn.usage = counted;
  for (const choice of Array.isArray(choices) ? choices : []) {
    const delta = field(choice, 'delta') ?? field(choice, 'message');
    turn.text += text(field(delta, 'content')) ?? '';
    turn.refusal += text(field(delta, 'refusal')) ?? '';
    const calls = field(delta, 'tool_calls');
    for (const [position, call] of (Array.isArray(calls) ? calls : []).entries()) {
      const index = count(field(call, 'index')) ?? position;
      const partial = turn.calls.get(index) ?? { name: '', arguments: '' };
      partial.name = text(field(field(call, 'function'), 'name')) ?? partial.name;
      partial.arguments += text(field(field(call, 'function'), 'arguments')) ?? '';
      turn.calls.set(index, partial);
    }
    const finish = finishReasonOf(field(choice, 'finish_reason'));
    if (finish !== undefined) turn.finish = finish;
  }
}

type RequestError =
  | { kind: 'http'; status: number; message: string; retryAfterMs?: number; param?: string }
  /** The connection, a hung request, or an answer that could not be read. Not retried when the host refused the request. */
  | { kind: 'connection'; message: string; retryable: boolean }
  /** An `error` event in the stream, or a reply the call cannot use. */
  | { kind: 'stream'; message: string; retryable: boolean };

type Read = { ok: true; turn: Turn } | { ok: false; error: RequestError };

const unreadable = (message: string): Read => ({ ok: false, error: { kind: 'connection', message, retryable: true } });

/** A non-streamed answer, for an endpoint that ignores `stream`. */
function turnOfJson(body: string): Read {
  const json = parsed(body);
  if (!json.ok) return unreadable('the model endpoint answered a body that is not JSON');
  const choices = field(json.value, 'choices');
  // As the Anthropic module reads a body it cannot use: a transient fault, asked again.
  if (!Array.isArray(choices) || choices.length === 0) return unreadable('the model endpoint answered with no choices');
  const turn = emptyTurn();
  turn.started = true;
  take(turn, { choices, usage: field(json.value, 'usage') });
  return { ok: true, turn };
}

/** The server sent events of a streamed completion. */
function turnOfStream(body: string): Read {
  const turn = emptyTurn();
  for (const event of body.replace(/\r\n/g, '\n').split('\n\n')) {
    const data = event
      .split('\n')
      .filter((line) => line.startsWith('data:'))
      .map((line) => line.slice('data:'.length).trimStart())
      .join('\n');
    if (data === '' || data === '[DONE]') continue;
    const json = parsed(data);
    if (!json.ok) return unreadable('the model stream carried an event that is not JSON');
    const error = field(json.value, 'error');
    if (error !== undefined && error !== null) {
      const kind = text(field(error, 'type')) ?? '';
      const refusedKey = refusedKeyOf(error);
      if (refusedKey !== undefined) return { ok: false, error: { kind: 'stream', message: authRefusal(refusedKey), retryable: false } };
      const words = text(field(error, 'message')) ?? `the model stream reported an error${kind === '' ? '' : ` of type ${kind}`}`;
      return { ok: false, error: { kind: 'stream', message: words, retryable: kind === 'server_error' } };
    }
    turn.started = true;
    take(turn, { choices: field(json.value, 'choices'), usage: field(json.value, 'usage') });
  }
  return { ok: true, turn };
}

function authRefusal(status: 401 | 403): string {
  return `the OpenAI API answered ${status} to the api_key setting: check that it is a current OpenAI API key that may use this model`;
}

/** The status an error inside a stream stands for when it refuses the key: OpenAI's code for a bad
 *  key, or the status a compatible vendor or proxy puts in `code`. */
function refusedKeyOf(error: unknown): 401 | 403 | undefined {
  const code = field(error, 'code');
  if (code === 'invalid_api_key' || code === 401) return 401;
  if (code === 403) return 403;
  return undefined;
}

/** A failed status as the SDK's `APIError` words it: the status, then the
 *  message the body carries. The body itself is never shown: a proxy's or a
 *  fake's may repeat the request's headers. A 401 or 403 is a text of the
 *  module's own, with nothing from the body: that answer is the one that
 *  repeats a key (partly masked). */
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

/** The request field a failed answer says it refused: the error's `param`. */
function refusedParamOf(body: string): string | undefined {
  const json = parsed(body.trim());
  return json.ok ? text(field(field(json.value, 'error'), 'param')) : undefined;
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

/** The statuses the OpenAI SDK retries; any other failed status is the call's. */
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
  const url = `${transport.baseUrl.replace(/\/+$/, '')}/chat/completions`;
  const headers = {
    'content-type': 'application/json',
    accept: 'application/json',
    authorization: `Bearer ${transport.apiKey}`,
    'user-agent': 'lf-models-openai/0.1.0',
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
      const param = refusedParamOf(answered);
      return { ok: false, error: { kind: 'http', status: reply.status, message: httpErrorMessage(reply.status, answered), ...(retryAfterMs !== undefined ? { retryAfterMs } : {}), ...(param !== undefined ? { param } : {}) } };
    }
    return (reply.headers.get('content-type') ?? '').startsWith('application/json') ? turnOfJson(answered) : turnOfStream(answered);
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

// ── A finished turn ─────────────────────────────────────────────────────────

interface Finished {
  ending: Ending;
  usage: TokenCounts;
}

/** A turn that carried a usable ending, or the retry that its absence is. */
type Settled = { ok: true; finished: Finished } | { ok: false; error: RequestError };

const NO_ANSWER = 'the model stream carried no answer and no usage';

function settle(turn: Turn): Settled {
  if (turn.refusal !== '') return { ok: false, error: { kind: 'stream', message: `the model refused: ${turn.refusal}`, retryable: false } };
  if (!turn.started) return { ok: false, error: { kind: 'connection', message: 'stream ended without producing a chat completion', retryable: true } };
  if (turn.finish === undefined) return { ok: false, error: { kind: 'connection', message: STREAM_CUT, retryable: true } };
  const ending = endingOf(turn.finish, turn.calls.size > 0);
  if (typeof ending === 'object') return { ok: false, error: { kind: 'stream', message: ending.failed, retryable: false } };
  // A reply with an answer and no counts was paid for: it keeps its answer and counts zero. One
  // with neither is no reply at all, and is asked again.
  if (turn.usage === undefined && turn.text === '' && turn.calls.size === 0) return { ok: false, error: { kind: 'connection', message: NO_ANSWER, retryable: true } };
  return { ok: true, finished: { ending, usage: turn.usage ?? { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 } } };
}

/** One request, retried, whose answer is a settled turn; a failure is the call's, with no key in it. */
async function oneTurn(transport: Transport, request: Record<string, unknown>): Promise<{ turn: Turn; finished: Finished }> {
  const body = JSON.stringify({ ...request, stream: true, stream_options: { include_usage: true } });
  const { backoff } = transport;
  for (let attempt = 1; ; attempt += 1) {
    const read = await requestWithBackoff(transport, body);
    if (!read.ok) {
      const failure = failed(read.error.message, transport.apiKey);
      if (read.error.kind === 'http' && read.error.status === 400) failure.refusedParam = read.error.param;
      throw failure;
    }
    const outcome = settle(read.turn);
    if (outcome.ok) return { turn: read.turn, finished: outcome.finished };
    // A turn that arrives unsettled (a cut stream, a missing usage) is retried as a connection error is.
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

function messagesFor(options: { system: string; user: string }): Array<{ role: string; content: string }> {
  // An empty system message has no use, and a caller with only a user turn has nothing to put there.
  return [...(options.system === '' ? [] : [{ role: 'system', content: options.system }]), { role: 'user', content: options.user }];
}

// ── A chat call ─────────────────────────────────────────────────────────────

/** The turns of one call, continued where the ceiling cut a reply off (`anthropicChatDetailed`'s loop). A model that refuses `reasoning_effort` (a 400 whose `param` is that field) is asked the same turn again without it, once; the turns after that send none. */
export async function chatDetailed(options: ChatOptions, transport: Transport): Promise<ChatReply> {
  const messages = messagesFor(options);
  let accumulated = '';
  const usage: TokenCounts = { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 };
  let cut = false;
  let continuations = 0;
  let effort = options.reasoningEffort;
  let effortDropped = false;
  for (;;) {
    let settled: { turn: Turn; finished: Finished };
    try {
      settled = await oneTurn(transport, {
        model: options.model,
        max_completion_tokens: options.maxTokens,
        messages,
        ...(effort !== undefined ? { reasoning_effort: effort } : {}),
      });
    } catch (error) {
      if (!(error instanceof ChatFailure && effort !== undefined && error.refusedParam === 'reasoning_effort')) throw error;
      effort = undefined;
      effortDropped = true;
      continue;
    }
    const { turn, finished } = settled;
    accumulated += turn.text;
    addUsage(usage, finished.usage);
    cut = finished.ending === 'max_tokens';
    if (!cut) break;
    // Truncated before any text: a continuation would push an empty assistant
    // turn, and OpenAI returns no reasoning to step down from.
    if (turn.text === '') break;
    if (continuations === options.maxContinuations) break;
    continuations += 1;
    messages.push({ role: 'assistant', content: turn.text }, { role: 'user', content: CONTINUE });
  }
  return { text: accumulated, truncated: cut, continuations, ...(effortDropped ? { effortDropped: true as const } : {}), usage };
}

/** A structured answer: one request, the function forced, its arguments the data. */
export async function chatStructured(options: Omit<ChatOptions, 'maxContinuations' | 'reasoningEffort'> & { structured: Structured }, transport: Transport): Promise<StructuredReply> {
  const { structured } = options;
  const { turn, finished } = await oneTurn(transport, {
    model: options.model,
    max_completion_tokens: options.maxTokens,
    messages: messagesFor(options),
    tools: [{ type: 'function', function: { name: structured.name, description: structured.description, parameters: structured.schema } }],
    tool_choice: { type: 'function', function: { name: structured.name } },
  });
  // A call severed at the ceiling is whatever the model had written when the room ran out, not a value it chose to finish on.
  if (finished.ending === 'max_tokens') {
    throw failed(`the model's "${structured.name}" function call was truncated at the output ceiling: its arguments are incomplete and cannot be trusted`, transport.apiKey);
  }
  const call = [...turn.calls.entries()].sort(([a], [b]) => a - b).map(([, one]) => one).find((one) => one.name === structured.name);
  if (call === undefined) {
    const seen = [...(turn.text === '' ? [] : ['text']), ...[...turn.calls.keys()].map(() => 'tool_use')].join(', ') || 'none';
    throw failed(`the model did not call the "${structured.name}" function (finish: ${finished.ending}, content blocks: ${seen})`, transport.apiKey);
  }
  const arguments_ = call.arguments === '' ? { ok: true as const, value: {} } : parsed(call.arguments);
  const value = arguments_.ok ? arguments_.value : undefined;
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    throw failed(`the model's "${structured.name}" function call carries arguments that are not a JSON object`, transport.apiKey);
  }
  const data: Record<string, unknown> = Object.fromEntries(Object.entries(value));
  return { data, usage: finished.usage };
}
