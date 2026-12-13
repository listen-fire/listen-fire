// The Slack Web API client: plain POSTs of form bodies over the host's fetch,
// pointed at the install's base URL (Slack, or the dev loop's fake), with a
// short cache on the reads a busy workspace repeats (the user and channel
// lookups every inbound message makes). The cache is kept per token and base
// URL for the life of the process.
//
// Two clients share one connection's cache of that name. The ordinary one
// waits what Slack's `Retry-After` asks, up to 120 seconds, at most 3 times
// in one call (Slack answers a rate limit near 60 seconds on the methods that
// read a channel's history and a thread's replies), and sends a failed read
// again through the kit's retry. A call's worst case is those 3 waits (360
// seconds) plus the kit's 20 second retry budget plus the requests, under the
// 600 seconds a host gives one module call by default. The bounded one serves a delivery's lookups (a channel's name, the
// app's bot user): Slack wants an answer to a delivery within three seconds,
// so a lookup that cannot answer quickly gives up rather than holding the
// delivery. It has a time limit, retries only as many times as the operator
// says, never waits on a rate limit (it fails at once), and keeps a failure
// for a while so an outage is not asked once per delivery. The delivery is
// still taken: the field the lookup would have read is named unknown on the
// arrival, and a listen whose filter reads it is reported undecided.

import { z } from 'zod';
import { RetriesExhaustedError, WriteMayHaveAppliedError, WriteNotAppliedError, isPolicyRefusal, retryingFetch, type AdapterModuleDefinition, type ModuleLog, type RetryFetchOptions } from 'module-kit';

const MINUTE = 60_000;

const slackCredsParser = z.object({
  accessToken: z.string(),
  teamId: z.string().optional(),
  enterpriseId: z.string().optional(),
  baseUrl: z.string().url().optional(),
});

/** How a delivery's lookups are bounded: the operator's to set at connect. A
 *  value that is not a whole number in range is the default. */
export interface SlackLookupSettings {
  /** `lookup_timeout_ms`: how long one call may take (2000). */
  timeoutMs: number;
  /** `lookup_retries`: calls retried after a failure (0). A call Slack
   *  rate-limits is never retried. */
  retries: number;
  /** `lookup_failure_cache_ms`: how long a failed lookup answers its failure
   *  before Slack is asked again (5000), so an outage is not asked once per
   *  delivery. */
  failureCacheMs: number;
}

export const DEFAULT_SLACK_LOOKUP_SETTINGS: SlackLookupSettings = { timeoutMs: 2000, retries: 0, failureCacheMs: 5000 };

/** The settings an install may give, all optional. */
export const SLACK_LOOKUP_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'lookup_timeout_ms', label: 'Lookup time limit in milliseconds (2000)', optional: true },
  { name: 'lookup_retries', label: 'Times a failed lookup is asked again (0)', optional: true },
  { name: 'lookup_failure_cache_ms', label: 'Milliseconds a failed lookup is remembered (5000)', optional: true },
];

/** The lookup bounds from an install's settings. */
export function lookupSettingsFrom(settings: Readonly<Record<string, string | undefined>>): SlackLookupSettings {
  const setting = (name: string, fallback: number, least: number) => {
    const raw = settings[name];
    const parsed = raw === undefined || raw.trim() === '' ? NaN : Number(raw);
    return Number.isInteger(parsed) && parsed >= least ? parsed : fallback;
  };
  return {
    timeoutMs: setting('lookup_timeout_ms', DEFAULT_SLACK_LOOKUP_SETTINGS.timeoutMs, 1),
    retries: setting('lookup_retries', DEFAULT_SLACK_LOOKUP_SETTINGS.retries, 0),
    failureCacheMs: setting('lookup_failure_cache_ms', DEFAULT_SLACK_LOOKUP_SETTINGS.failureCacheMs, 0),
  };
}

/** What a failed call throws. `code` says which way it failed; Slack's own
 *  error code is `data.error` for a refusal by Slack (`ok: false`). */
export class SlackApiError extends Error {
  readonly code: 'slack_webapi_platform_error' | 'slack_webapi_http_error' | 'slack_webapi_rate_limited_error' | 'slack_webapi_request_error';
  /** The whole answer, for a refusal by Slack. */
  readonly data?: SlackFailure;
  readonly statusCode?: number;
  /** Seconds Slack asked to wait, for a rate limit. */
  readonly retryAfter?: number;

  private constructor(code: SlackApiError['code'], message: string, extra: { data?: SlackFailure; statusCode?: number; retryAfter?: number; cause?: unknown } = {}) {
    super(message, extra.cause === undefined ? undefined : { cause: extra.cause });
    this.name = 'SlackApiError';
    this.code = code;
    if (extra.data !== undefined) this.data = extra.data;
    if (extra.statusCode !== undefined) this.statusCode = extra.statusCode;
    if (extra.retryAfter !== undefined) this.retryAfter = extra.retryAfter;
  }

  static platform(data: SlackFailure): SlackApiError {
    return new SlackApiError('slack_webapi_platform_error', `An API error occurred: ${data.error}`, { data });
  }
  static http(statusCode: number): SlackApiError {
    return new SlackApiError('slack_webapi_http_error', `An HTTP protocol error occurred: statusCode = ${statusCode}`, { statusCode });
  }
  static rateLimited(retryAfter: number): SlackApiError {
    return new SlackApiError('slack_webapi_rate_limited_error', `A rate-limit has been reached, you may retry this request in ${retryAfter} seconds`, { retryAfter });
  }
  static request(what: string, cause?: unknown): SlackApiError {
    return new SlackApiError('slack_webapi_request_error', `A request error occurred: ${what}`, { cause });
  }
  /** A rate limit the ordinary client will not wait out: names the method and the wait Slack asked for. */
  static rateLimitNotWaited(why: string, retryAfter: number): SlackApiError {
    return new SlackApiError('slack_webapi_rate_limited_error', why, { retryAfter });
  }
  static noRetryHeader(url: string, header: string | null): SlackApiError {
    return new SlackApiError('slack_webapi_http_error', `Retry header did not contain a valid timeout (url: ${url}, retry-after header: ${header})`, { statusCode: 429 });
  }
}

/** Slack's refusal: an answer with `ok` false or missing. */
export interface SlackFailure {
  ok: false;
  error?: string;
  response_metadata?: { messages?: string[]; [field: string]: unknown };
  [field: string]: unknown;
}

/** Slack's answer to a call that worked: the fields this module reads. */
export interface SlackAnswer {
  ok: true;
  error?: string;
  response_metadata?: { next_cursor?: string; messages?: string[]; [field: string]: unknown };
  /** `auth.test`: the app's bot user and bot. */
  user_id?: string;
  bot_id?: string;
  /** `users.list` answers user records, `conversations.members` user ids. */
  members?: unknown[];
  channels?: unknown[];
  messages?: unknown[];
  channel?: { is_member?: boolean; [field: string]: unknown };
  user?: { profile?: { email?: unknown; [field: string]: unknown }; [field: string]: unknown };
  file?: { url_private_download?: string; url_private?: string; [field: string]: unknown };
  /** `chat.postMessage`. */
  ts?: string;
  /** `files.getUploadURLExternal`. */
  upload_url?: string;
  file_id?: string;
}

/** A call's parameters: sent as a form, any value that is not text, a number
 *  or a boolean sent as JSON. `undefined` and `null` are left out. */
export type SlackParams = Readonly<Record<string, unknown>>;

/** What a delivery's lookups are bounded by, and where the clock for waits comes from. */
export interface SlackClientOptions {
  token: string;
  /** Slack's API (`https://slack.com/api/`), or a fake's. */
  baseUrl?: string;
  /** The host's fetch: every request goes through it. */
  fetch: typeof fetch;
  lookup?: SlackLookupSettings;
  /** The kit's retry knobs for the ordinary client; the bounded client waits with `sleep` too. */
  retry?: Pick<RetryFetchOptions, 'sleep' | 'attempts' | 'budgetMs' | 'random' | 'now'>;
  /** Told of each wait before a retry of the ordinary client. */
  log?: ModuleLog;
}

const DEFAULT_BASE_URL = 'https://slack.com/api/';

/** The methods that only read, although every Slack call is a POST: the kit
 *  sends a read again after a failure, and a write only when Slack refused it. */
const READS = [
  'auth.test',
  'users.list',
  'users.info',
  'conversations.list',
  'conversations.info',
  'conversations.members',
  'conversations.history',
  'conversations.replies',
  'files.info',
  'files.getUploadURLExternal',
].map((method) => ({ method: 'POST', path: method }));

/** How long each read is kept; a method not named is never cached. */
const TTL_MS: Readonly<Record<string, number>> = {
  'users.list': 1 * MINUTE,
  'conversations.info': 1 * MINUTE,
  'conversations.members': 1 * MINUTE,
  // Sender-email resolution (`users.info`) runs on every inbound message the
  // shared movements bot processes; profiles/emails are stable, so a 5-minute
  // cache collapses repeated lookups of the same user to one call per window.
  'users.info': 5 * MINUTE,
  // The app's bot user, whom a message `Mentions App` names: read for
  // every inbound message, fixed for the life of the token.
  'auth.test': 60 * MINUTE,
};

/** A call's answer, settled or in flight: callers asking while one is in
 *  flight share it. Kept for the life of the process, one per token, base URL
 *  and kind of client. */
type CallCache = Map<string, Promise<SlackAnswer>>;

const caches = new Map<string, CallCache>();

function cacheFor(kind: 'ordinary' | 'bounded', token: string, baseUrl: string): CallCache {
  const key = `${kind}:${token}:${baseUrl}`;
  const found = caches.get(key);
  if (found !== undefined) return found;
  const made: CallCache = new Map();
  caches.set(key, made);
  return made;
}

/** The body Slack's form takes: each parameter as `key=value`, text escaped as
 *  a URL component, anything that is not text, a number or a boolean as JSON. */
function formBody(params: SlackParams): string {
  const pairs: string[] = [];
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === null) continue;
    const text =
      typeof value === 'string' ? value
      : typeof value === 'number' ? (Number.isFinite(value) ? String(value) : '')
      : typeof value === 'boolean' ? String(value)
      : JSON.stringify(value);
    pairs.push(`${encodeURIComponent(key)}=${encodeURIComponent(text)}`);
  }
  return pairs.join('&');
}

/** `Retry-After` as whole seconds, or nothing when Slack sent none that is a number. */
function retryAfterSeconds(header: string | null): number | undefined {
  if (header === null) return undefined;
  const seconds = Number.parseInt(header, 10);
  return Number.isNaN(seconds) ? undefined : seconds;
}

/** The longest one rate limit wait the ordinary client sits through, and how many it sits through in one call. */
const MAX_RATE_LIMIT_WAIT_SECONDS = 120;
const MAX_RATE_LIMIT_WAITS = 3;

/** Raised under the kit's retry to end a call at once: the kit lets an error named `AbortError` through without asking again, and `reason` is what the caller gets. */
class RateLimitStop extends Error {
  override readonly name = 'AbortError';
  constructor(readonly reason: SlackApiError) {
    super(reason.message);
  }
}

const sleepFor = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

/** One client's calls. The methods are Slack's own names, nested as its
 *  documentation does (`api.conversations.info(...)`); each takes the
 *  method's parameters and answers Slack's reply or throws a `SlackApiError`. */
export class SlackWebApi {
  readonly token: string;
  private readonly url: string;
  private readonly cache: CallCache;
  private readonly failureTtlMs: number;
  private readonly hostFetch: typeof fetch;
  private readonly retry: SlackClientOptions['retry'];
  private readonly log: ModuleLog | undefined;
  private readonly bounds?: { timeoutMs: number; retries: number };
  private readonly sleep: (ms: number) => Promise<void>;

  constructor(options: { token: string; baseUrl: string; fetch: typeof fetch; cache: CallCache; failureTtlMs: number; bounds?: { timeoutMs: number; retries: number }; retry?: SlackClientOptions['retry']; log?: ModuleLog }) {
    this.token = options.token;
    this.url = options.baseUrl.endsWith('/') ? options.baseUrl : `${options.baseUrl}/`;
    this.cache = options.cache;
    this.failureTtlMs = options.failureTtlMs;
    if (options.bounds !== undefined) this.bounds = options.bounds;
    this.sleep = options.retry?.sleep ?? sleepFor;
    this.hostFetch = options.fetch;
    this.retry = options.retry;
    this.log = options.log;
  }

  /** The fetch for one call. The bounded client sends each request once itself.
   *  The ordinary client's is the kit's retry over a layer that waits out a
   *  rate limit: that layer answers a 429 before the kit sees it, so the kit's
   *  20 second budget never decides how long a rate limit is waited. One layer
   *  per call, so the 3 waits are the call's. */
  private fetchFor(method: string): typeof fetch {
    if (this.bounds !== undefined) return this.hostFetch;
    let waits = 0;
    const waitingOutRateLimits: typeof fetch = async (input, init) => {
      for (;;) {
        const response = await this.hostFetch(input, init);
        if (response.status !== 429) return response;
        const seconds = retryAfterSeconds(response.headers.get('retry-after'));
        // No usable Retry-After: the kit's own wait applies.
        if (seconds === undefined) return response;
        await response.body?.cancel().catch(() => undefined);
        if (seconds > MAX_RATE_LIMIT_WAIT_SECONDS) {
          throw new RateLimitStop(SlackApiError.rateLimitNotWaited(`Slack rate-limited ${method} and asked to wait ${seconds} seconds; this module waits at most ${MAX_RATE_LIMIT_WAIT_SECONDS} seconds`, seconds));
        }
        if (waits >= MAX_RATE_LIMIT_WAITS) {
          throw new RateLimitStop(SlackApiError.rateLimitNotWaited(`Slack rate-limited ${method} again after ${MAX_RATE_LIMIT_WAITS} waits (it now asked to wait ${seconds} seconds); this module waits at most ${MAX_RATE_LIMIT_WAITS} times in one call`, seconds));
        }
        waits += 1;
        this.log?.warn(`[SlackAdapter] Slack rate-limited ${method}; waiting ${seconds}s (wait ${waits} of ${MAX_RATE_LIMIT_WAITS})`);
        await this.sleep(seconds * 1000);
      }
    };
    return retryingFetch(waitingOutRateLimits, {
      ...this.retry,
      declared: { onlyReads: READS },
      onRetry: (retry) => this.log?.warn(`[SlackAdapter] Slack call failed (${retry.because}); asking again in ${retry.waitMs}ms (attempt ${retry.attempt} of ${retry.of})`),
    });
  }

  readonly auth = { test: () => this.call('auth.test') };
  readonly users = {
    list: (params: SlackParams) => this.call('users.list', params),
    info: (params: SlackParams) => this.call('users.info', params),
  };
  readonly conversations = {
    list: (params: SlackParams) => this.call('conversations.list', params),
    info: (params: SlackParams) => this.call('conversations.info', params),
    members: (params: SlackParams) => this.call('conversations.members', params),
    history: (params: SlackParams) => this.call('conversations.history', params),
    replies: (params: SlackParams) => this.call('conversations.replies', params),
    join: (params: SlackParams) => this.call('conversations.join', params),
  };
  readonly chat = { postMessage: (params: SlackParams) => this.call('chat.postMessage', params) };
  readonly reactions = { add: (params: SlackParams) => this.call('reactions.add', params) };
  readonly files = {
    info: (params: SlackParams) => this.call('files.info', params),
    getUploadURLExternal: (params: SlackParams) => this.call('files.getUploadURLExternal', params),
    completeUploadExternal: (params: SlackParams) => this.call('files.completeUploadExternal', params),
  };

  /** A Web API method by its name. */
  call(method: string, params: SlackParams = {}): Promise<SlackAnswer> {
    const ttl = TTL_MS[method];
    if (ttl === undefined) return this.request(method, params);
    const key = JSON.stringify([method, params]);
    const cached = this.cache.get(key);
    if (cached !== undefined) return cached;

    const answer = this.request(method, params);
    this.cache.set(key, answer);
    // Unref'd: an eviction timer must not keep a host process alive.
    const evictAfter = (ms: number) => {
      setTimeout(() => {
        if (this.cache.get(key) === answer) this.cache.delete(key);
      }, ms).unref();
    };
    answer.then(
      () => evictAfter(ttl),
      () => evictAfter(this.failureTtlMs),
    );
    return answer;
  }

  private async request(method: string, params: SlackParams): Promise<SlackAnswer> {
    if (this.bounds === undefined) return this.attempt(method, params);
    const { timeoutMs, retries } = this.bounds;
    for (let tried = 0; ; tried++) {
      try {
        return await this.withinTime(timeoutMs, (signal) => this.attempt(method, params, signal));
      } catch (error) {
        // Slack answering no, or telling the app to wait, is not a failure to ask again.
        const asksAgain = error instanceof SlackApiError && error.code !== 'slack_webapi_platform_error' && error.code !== 'slack_webapi_rate_limited_error';
        if (!asksAgain || tried >= retries) throw error;
        await this.sleep(1000 * 2 ** tried);
      }
    }
  }

  /** `run`, given up on after `ms`: the request is aborted, and the wait ends even if the host's fetch ignores the abort. */
  private async withinTime<T>(ms: number, run: (signal: AbortSignal) => Promise<T>): Promise<T> {
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timedOut = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        controller.abort();
        reject(SlackApiError.request(`timeout of ${ms}ms exceeded`));
      }, ms);
    });
    const running = run(controller.signal);
    // The call this race gives up on may still fail later; nobody is waiting on it then.
    running.catch(() => undefined);
    try {
      return await Promise.race([running, timedOut]);
    } finally {
      clearTimeout(timer);
    }
  }

  private async attempt(method: string, params: SlackParams, signal?: AbortSignal): Promise<SlackAnswer> {
    const url = `${this.url}${method}`;
    let response: Response;
    try {
      response = await this.fetchFor(method)(url, {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${this.token}`,
          'Content-Type': 'application/x-www-form-urlencoded',
          Accept: 'application/json, text/plain, */*',
        },
        body: formBody(params),
        ...(signal !== undefined ? { signal } : {}),
      });
    } catch (error) {
      if (error instanceof RateLimitStop) throw error.reason;
      // The kit's own verdicts (a retry that ran out, a write that may have been applied, a refusal by the host) are the caller's to read.
      if (
        error instanceof SlackApiError ||
        error instanceof RetriesExhaustedError ||
        error instanceof WriteMayHaveAppliedError ||
        error instanceof WriteNotAppliedError ||
        isPolicyRefusal(error)
      ) {
        throw error;
      }
      throw SlackApiError.request(error instanceof Error ? error.message : String(error), error);
    }
    if (response.status === 429) {
      const header = response.headers.get('retry-after');
      await response.body?.cancel().catch(() => undefined);
      const seconds = retryAfterSeconds(header);
      throw seconds === undefined ? SlackApiError.noRetryHeader(url, header) : SlackApiError.rateLimited(seconds);
    }
    if (response.status !== 200) {
      await response.body?.cancel().catch(() => undefined);
      throw SlackApiError.http(response.status);
    }
    const text = await response.text();
    const data = parseAnswer(text);
    if (data.ok !== true) throw SlackApiError.platform(data);
    return data;
  }
}

/** Slack's answer: JSON, or text that is not JSON and is then the error. */
function parseAnswer(text: string): SlackAnswer | SlackFailure {
  let parsed: SlackAnswer | SlackFailure | null;
  try {
    parsed = JSON.parse(text);
  } catch {
    return { ok: false, error: text };
  }
  return typeof parsed === 'object' && parsed !== null && !Array.isArray(parsed) ? parsed : { ok: false, error: text };
}

/** A connection's two clients over one host fetch. */
export class SlackAPIClient {
  /** For everything a run reads and writes. */
  readonly api: SlackWebApi;
  /** For a delivery's lookups: bounded by the operator's settings, and a
   *  rate-limited call fails at once. */
  readonly lookups: SlackWebApi;

  constructor({ token, baseUrl = DEFAULT_BASE_URL, fetch: hostFetch, lookup = DEFAULT_SLACK_LOOKUP_SETTINGS, retry, log }: SlackClientOptions) {
    this.api = new SlackWebApi({ token, baseUrl, fetch: hostFetch, cache: cacheFor('ordinary', token, baseUrl), failureTtlMs: 0, retry, log });
    this.lookups = new SlackWebApi({
      token,
      baseUrl,
      fetch: hostFetch,
      cache: cacheFor('bounded', token, baseUrl),
      failureTtlMs: lookup.failureCacheMs,
      bounds: { timeoutMs: lookup.timeoutMs, retries: lookup.retries },
      retry,
    });
  }
}

/** A connection's clients, over the host's fetch. */
export function createSlackClient(options: SlackClientOptions): SlackAPIClient {
  return new SlackAPIClient(options);
}

export { slackCredsParser };
