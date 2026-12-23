// The Slack Web API client: plain POSTs of form bodies over the host's fetch,
// pointed at the install's base URL (Slack, or the dev loop's fake), with a
// short cache on the reads a busy workspace repeats (the user and channel
// lookups every inbound message makes). The cache is kept per token and base
// URL for as long as the loaded copy lives, and an entry's age is read from the
// clock when it is asked for: a component runs timers only while a call does,
// so nothing here waits on one, and a call never needs the cache for a right
// answer.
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
import type { WriteOutcome } from 'engine-contracts';
import type { AdapterModuleDefinition, ModuleLog } from 'module-kit/define';
import { RetriesExhaustedError, declaredRequests, endedByHost, isPolicyRefusal, isRead, retryingFetch, type RetryFetchOptions } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import packageJson from './package.json';

const MINUTE = 60_000;

const slackCredsParser = z.object({
  accessToken: z.string(),
  teamId: z.string().optional(),
  enterpriseId: z.string().optional(),
  baseUrl: z.string().url().optional(),
});

/** How a delivery's lookups are bounded: the operator's to set at connect. A
 *  value that is not a whole number in range fails by name. */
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

/** The lookup bounds from an install's settings. A setting that is given and is not a whole number of at least its least throws, naming it: it is never replaced by the default. */
export function lookupSettingsFrom(settings: Readonly<Record<string, string | undefined>>): SlackLookupSettings {
  const setting = (name: string, fallback: number, least: number) => {
    const raw = settings[name];
    if (raw === undefined) return fallback;
    const parsed = raw.trim() === '' ? NaN : Number(raw);
    if (!Number.isInteger(parsed) || parsed < least) {
      throw new Error(`@lf/slack: the setting ${name} must be a whole number, at least ${least}; it is ${JSON.stringify(raw)}.`);
    }
    return parsed;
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
  /** What the failure says of a write: it was not applied, or it may have been. Absent on a read's failure. The host reads it off the error. */
  readonly writeOutcome?: WriteOutcome;

  private constructor(code: SlackApiError['code'], message: string, extra: { data?: SlackFailure; statusCode?: number; retryAfter?: number; cause?: unknown; writeOutcome?: WriteOutcome } = {}) {
    super(message, extra.cause === undefined ? undefined : { cause: extra.cause });
    this.name = 'SlackApiError';
    this.code = code;
    if (extra.data !== undefined) this.data = extra.data;
    if (extra.statusCode !== undefined) this.statusCode = extra.statusCode;
    if (extra.retryAfter !== undefined) this.retryAfter = extra.retryAfter;
    if (extra.writeOutcome !== undefined) this.writeOutcome = extra.writeOutcome;
  }

  /** Slack answered `ok: false`. `outcome` is what that says of a write; `credential` appends that Slack refused the token. */
  static platform(data: SlackFailure, outcome?: WriteOutcome, credential = false): SlackApiError {
    return new SlackApiError('slack_webapi_platform_error', `An API error occurred: ${data.error}${credential ? REFUSED_TOKEN : ''}`, { data, ...(outcome !== undefined ? { writeOutcome: outcome } : {}) });
  }
  static http(statusCode: number, outcome?: WriteOutcome, credential = false): SlackApiError {
    return new SlackApiError('slack_webapi_http_error', `An HTTP protocol error occurred: statusCode = ${statusCode}${credential ? REFUSED_TOKEN : ''}`, { statusCode, ...(outcome !== undefined ? { writeOutcome: outcome } : {}) });
  }
  static rateLimited(retryAfter: number, outcome?: WriteOutcome): SlackApiError {
    return new SlackApiError('slack_webapi_rate_limited_error', `A rate-limit has been reached, you may retry this request in ${retryAfter} seconds`, { retryAfter, ...(outcome !== undefined ? { writeOutcome: outcome } : {}) });
  }
  static request(what: string, cause?: unknown, outcome?: WriteOutcome): SlackApiError {
    return new SlackApiError('slack_webapi_request_error', `A request error occurred: ${what}`, { cause, ...(outcome !== undefined ? { writeOutcome: outcome } : {}) });
  }
  /** A rate limit the ordinary client will not wait out: names the method and the wait Slack asked for. */
  static rateLimitNotWaited(why: string, retryAfter: number, outcome?: WriteOutcome): SlackApiError {
    return new SlackApiError('slack_webapi_rate_limited_error', why, { retryAfter, ...(outcome !== undefined ? { writeOutcome: outcome } : {}) });
  }
  static noRetryHeader(url: string, header: string | null, outcome?: WriteOutcome): SlackApiError {
    return new SlackApiError('slack_webapi_http_error', `Retry header did not contain a valid timeout (url: ${url}, retry-after header: ${header})`, { statusCode: 429, ...(outcome !== undefined ? { writeOutcome: outcome } : {}) });
  }
}

const REFUSED_TOKEN = '. Slack refused the bot token: reconnect the @lf/slack credential.';

/** The codes Slack answers with `ok: false` when it did not accept the bot token. */
const CREDENTIAL_CODES: ReadonlySet<string> = new Set(['invalid_auth', 'not_authed', 'token_revoked', 'token_expired', 'account_inactive']);

/** The codes Slack answers with `ok: false` that do not say it did not act: its own documentation says some of the operation may have succeeded. */
const MAY_HAVE_APPLIED_CODES: ReadonlySet<string> = new Set(['internal_error', 'fatal_error', 'service_unavailable', 'request_timeout']);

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

/** How long a call waits out Slack's rate limit, how long a refused token rests, and how long a read is kept: the operator's to set at connect. A value outside its range, or not a whole number, fails by name. */
export interface SlackCallSettings {
  /** `rate_limit_wait_seconds`: the longest one rate limit wait of the ordinary client (120). */
  rateLimitWaitSeconds: number;
  /** `rate_limit_waits`: how many such waits one call sits through (3). */
  rateLimitWaits: number;
  /** `refused_token_seconds`: how long a token Slack refused is not sent again (30). */
  refusedTokenSeconds: number;
  /** `cache_seconds`: how long `users.list`, `conversations.info` and `conversations.members` are kept (60). `users.info` is kept five times as long, `auth.test` sixty times. */
  cacheSeconds: number;
}

export const DEFAULT_SLACK_CALL_SETTINGS: SlackCallSettings = { rateLimitWaitSeconds: 120, rateLimitWaits: 3, refusedTokenSeconds: 30, cacheSeconds: 60 };

/** A bound of each setting, said once: the error text and the label read from it. */
const CALL_SETTING_RANGES = {
  rate_limit_wait_seconds: { least: 1, most: 3600 },
  rate_limit_waits: { least: 0, most: 20 },
  refused_token_seconds: { least: 0, most: 3600 },
  cache_seconds: { least: 0, most: 600 },
} as const;

export const SLACK_CALL_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'rate_limit_wait_seconds', label: `The longest one rate limit wait of a run's call, in seconds, ${CALL_SETTING_RANGES.rate_limit_wait_seconds.least} to ${CALL_SETTING_RANGES.rate_limit_wait_seconds.most} (${DEFAULT_SLACK_CALL_SETTINGS.rateLimitWaitSeconds})`, optional: true },
  { name: 'rate_limit_waits', label: `How many rate limit waits one call of a run sits through, ${CALL_SETTING_RANGES.rate_limit_waits.least} to ${CALL_SETTING_RANGES.rate_limit_waits.most} (${DEFAULT_SLACK_CALL_SETTINGS.rateLimitWaits})`, optional: true },
  { name: 'refused_token_seconds', label: `How long a token Slack refused is not sent again, in seconds, ${CALL_SETTING_RANGES.refused_token_seconds.least} to ${CALL_SETTING_RANGES.refused_token_seconds.most} (${DEFAULT_SLACK_CALL_SETTINGS.refusedTokenSeconds})`, optional: true },
  { name: 'cache_seconds', label: `How long a read of the users, a channel or its members is kept, in seconds, ${CALL_SETTING_RANGES.cache_seconds.least} to ${CALL_SETTING_RANGES.cache_seconds.most}; a user's profile is kept 5 times as long, the app's own identity 60 times (${DEFAULT_SLACK_CALL_SETTINGS.cacheSeconds})`, optional: true },
];

/** The call settings from an install's settings. One that is given and is not a whole number in its range throws, naming it: it is never replaced by the default. */
export function callSettingsFrom(settings: Readonly<Record<string, string | undefined>>): SlackCallSettings {
  const setting = (name: keyof typeof CALL_SETTING_RANGES, fallback: number) => {
    const raw = settings[name];
    if (raw === undefined) return fallback;
    const { least, most } = CALL_SETTING_RANGES[name];
    const parsed = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
    if (!Number.isSafeInteger(parsed) || parsed < least || parsed > most) {
      throw new Error(`@lf/slack: the setting ${name} must be a whole number from ${least} to ${most}; it is ${JSON.stringify(raw)}.`);
    }
    return parsed;
  };
  return {
    rateLimitWaitSeconds: setting('rate_limit_wait_seconds', DEFAULT_SLACK_CALL_SETTINGS.rateLimitWaitSeconds),
    rateLimitWaits: setting('rate_limit_waits', DEFAULT_SLACK_CALL_SETTINGS.rateLimitWaits),
    refusedTokenSeconds: setting('refused_token_seconds', DEFAULT_SLACK_CALL_SETTINGS.refusedTokenSeconds),
    cacheSeconds: setting('cache_seconds', DEFAULT_SLACK_CALL_SETTINGS.cacheSeconds),
  };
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
  calls?: SlackCallSettings;
  /** The kit's retry knobs for the ordinary client; the bounded client waits with `sleep` too. */
  retry?: Pick<RetryFetchOptions, 'sleep' | 'attempts' | 'budgetMs' | 'random' | 'now'>;
  /** Told of each wait before a retry of the ordinary client. */
  log?: ModuleLog;
}

const DEFAULT_BASE_URL = 'https://slack.com/api/';

/** The methods that only read, although every Slack call is a POST: declared in package.json (`lf.kit.onlyReads`), which is where the kit's retry and the module test tool read them from. The kit sends a read again after a failure, and a write only when Slack refused it. */
const DECLARED = declaredRequests(packageJson);

/** How long each read is kept, in multiples of `cache_seconds`; a method not named is never cached. */
const CACHE_MULTIPLE: Readonly<Record<string, number>> = {
  'users.list': 1,
  'conversations.info': 1,
  'conversations.members': 1,
  // Sender-email resolution (`users.info`) runs on every inbound message the
  // shared movements bot processes; profiles/emails are stable, so a 5-minute
  // cache collapses repeated lookups of the same user to one call per window.
  'users.info': 5,
  // The app's bot user, whom a message `Mentions App` names: read for
  // every inbound message, fixed for the life of the token.
  'auth.test': 60,
};

/** A call's answer, settled or in flight: callers asking while one is in
 *  flight share it. `expiresAt` is set once it settles. Kept as long as the
 *  loaded copy lives, one cache per token, base URL and kind of client. */
interface CachedCall {
  answer: Promise<SlackAnswer>;
  expiresAt?: number;
}
type CallCache = Map<string, CachedCall>;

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

/** Raised under the kit's retry to end a call at once: the kit lets an error named `AbortError` through without asking again, and `reason` is what the caller gets. */
class RateLimitStop extends Error {
  override readonly name = 'AbortError';
  constructor(readonly reason: SlackApiError) {
    super(reason.message);
  }
}

/** Tokens Slack refused, by base URL and token, and until when each is not sent again. Kept as long as the loaded copy lives. */
/** `again` makes the error a call of a kind would get: a write's says it was not applied. */
const refusedTokens = new Map<string, { until: number; again: (write: boolean) => SlackApiError }>();

/** Failures kept for a while, by base URL, token and what was asked, and until when. */
const keptFailures = new Map<string, { until: number; error: unknown }>();

const sleepFor = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

/** One client's calls. The methods are Slack's own names, nested as its
 *  documentation does (`api.conversations.info(...)`); each takes the
 *  method's parameters and answers Slack's reply or throws a `SlackApiError`. */
export class SlackWebApi {
  readonly token: string;
  /** The origin the API base URL names: where a private link or an upload address on the install's own server may be. Nothing when the base URL is not a web address. */
  readonly origin: string | undefined;
  private readonly url: string;
  private readonly cache: CallCache;
  private readonly failureTtlMs: number;
  private readonly calls: SlackCallSettings;
  private readonly hostFetch: typeof fetch;
  private readonly retry: SlackClientOptions['retry'];
  private readonly log: ModuleLog | undefined;
  private readonly bounds?: { timeoutMs: number; retries: number };
  private readonly sleep: (ms: number) => Promise<void>;
  private readonly now: () => number;
  private readonly refusedKey: string;

  constructor(options: { token: string; baseUrl: string; fetch: typeof fetch; cache: CallCache; failureTtlMs: number; calls: SlackCallSettings; bounds?: { timeoutMs: number; retries: number }; retry?: SlackClientOptions['retry']; log?: ModuleLog }) {
    this.token = options.token;
    this.url = options.baseUrl.endsWith('/') ? options.baseUrl : `${options.baseUrl}/`;
    this.origin = URL.canParse(this.url) ? new URL(this.url).origin : undefined;
    this.cache = options.cache;
    this.failureTtlMs = options.failureTtlMs;
    this.calls = options.calls;
    if (options.bounds !== undefined) this.bounds = options.bounds;
    this.sleep = options.retry?.sleep ?? sleepFor;
    this.now = options.retry?.now ?? Date.now;
    this.refusedKey = `${this.url}|${this.token}`;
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
        if (seconds > this.calls.rateLimitWaitSeconds) {
          throw new RateLimitStop(SlackApiError.rateLimitNotWaited(`Slack rate-limited ${method} and asked to wait ${seconds} seconds; this module waits at most ${this.calls.rateLimitWaitSeconds} seconds (raise the setting rate_limit_wait_seconds)`, seconds, this.refusedWrite(method)));
        }
        if (waits >= this.calls.rateLimitWaits) {
          throw new RateLimitStop(SlackApiError.rateLimitNotWaited(`Slack rate-limited ${method} again after ${this.calls.rateLimitWaits} waits (it now asked to wait ${seconds} seconds); this module waits at most ${this.calls.rateLimitWaits} times in one call (raise the setting rate_limit_waits)`, seconds, this.refusedWrite(method)));
        }
        waits += 1;
        this.log?.warn(`[SlackAdapter] Slack rate-limited ${method}; waiting ${seconds}s (wait ${waits} of ${this.calls.rateLimitWaits})`);
        await this.sleep(seconds * 1000);
      }
    };
    return retryingFetch(waitingOutRateLimits, {
      ...this.retry,
      declared: DECLARED,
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

  /** Whether a method only reads. Every call is a POST, so the name says. */
  private reads(method: string): boolean {
    return isRead('POST', `${this.url}${method}`, DECLARED);
  }

  /** What a failure Slack refused outright says of a write: it did not act. A read has no verdict. */
  private refusedWrite(method: string): WriteOutcome | undefined {
    return this.reads(method) ? undefined : 'not_applied';
  }

  /** A Web API method by its name. */
  call(method: string, params: SlackParams = {}): Promise<SlackAnswer> {
    const multiple = CACHE_MULTIPLE[method];
    if (multiple === undefined) return this.request(method, params);
    const ttl = multiple * this.calls.cacheSeconds * 1000;
    const key = JSON.stringify([method, params]);
    const now = this.now();
    const cached = this.cache.get(key);
    if (cached !== undefined && (cached.expiresAt === undefined || cached.expiresAt > now)) return cached.answer;

    // Entries nobody asked for again are dropped as a new one is made, since no timer does it.
    for (const [other, entry] of this.cache) if (entry.expiresAt !== undefined && entry.expiresAt <= now) this.cache.delete(other);
    const entry: CachedCall = { answer: this.request(method, params) };
    this.cache.set(key, entry);
    const settledFor = (ms: number) => {
      entry.expiresAt = this.now() + ms;
    };
    entry.answer.then(
      () => settledFor(ttl),
      () => settledFor(this.failureTtlMs),
    );
    return entry.answer;
  }

  /** `ask`, unless it failed within the last `ms` for this token: then that failure is thrown again, without asking. For what is asked beside a read (a hint on a description), so a Slack that is failing is not asked once per description. */
  async withFailureKept<T>(options: { what: string; ms: number }, ask: () => Promise<T>): Promise<T> {
    const key = `${this.url}|${this.token}|${options.what}`;
    const kept = keptFailures.get(key);
    if (kept !== undefined && kept.until > this.now()) throw kept.error;
    try {
      return await ask();
    } catch (error) {
      const now = this.now();
      for (const [other, failure] of keptFailures) if (failure.until <= now) keptFailures.delete(other);
      keptFailures.set(key, { until: now + options.ms, error });
      throw error;
    }
  }

  /** How many calls the cache holds, settled or in flight. */
  cacheSize(): number {
    return this.cache.size;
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
  private async withinTime<T>(ms: number, run: (signal: AbortSignal | undefined) => Promise<T>): Promise<T> {
    // A component has no AbortController: the race below ends the wait there.
    const controller = typeof AbortController === 'function' ? new AbortController() : undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timedOut = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        controller?.abort();
        reject(SlackApiError.request(`timeout of ${ms}ms exceeded`));
      }, ms);
    });
    const running = run(controller?.signal);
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
    const refused = refusedTokens.get(this.refusedKey);
    if (refused !== undefined && refused.until > this.now()) throw refused.again(!this.reads(method));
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
        // The Bearer header must never follow a redirect to another host; a 3xx is read below as a failed answer.
        redirect: 'manual',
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
        isPolicyRefusal(error) ||
        // The call is over: the bounded client's own wait and ask again would only meet the host's refusal.
        endedByHost(error)
      ) {
        throw error;
      }
      throw SlackApiError.request(error instanceof Error ? error.message : String(error), error);
    }
    const write = !this.reads(method);
    const refusedToken = (again: (write: boolean) => SlackApiError): SlackApiError => {
      const now = this.now();
      for (const [other, entry] of refusedTokens) if (entry.until <= now) refusedTokens.delete(other);
      refusedTokens.set(this.refusedKey, { until: now + this.calls.refusedTokenSeconds * 1000, again });
      return again(write);
    };
    if (response.status === 429) {
      const header = response.headers.get('retry-after');
      await response.body?.cancel().catch(() => undefined);
      const seconds = retryAfterSeconds(header);
      // A 429 is Slack saying it did not act.
      const outcome = write ? 'not_applied' : undefined;
      throw seconds === undefined ? SlackApiError.noRetryHeader(url, header, outcome) : SlackApiError.rateLimited(seconds, outcome);
    }
    if (response.status !== 200) {
      await response.body?.cancel().catch(() => undefined);
      const status = response.status;
      const failed = (forWrite: boolean) => SlackApiError.http(status, forWrite ? outcomeOfStatus(status) : undefined, status === 401);
      throw status === 401 ? refusedToken(failed) : failed(write);
    }
    let text: string;
    try {
      text = await response.text();
    } catch (error) {
      // Slack answered 200, so a write was acted on; a body that could not be read says nothing of how.
      throw SlackApiError.request(error instanceof Error ? error.message : String(error), error, write ? 'may_have_applied' : undefined);
    }
    const { data, readable } = parseAnswer(text);
    if (data.ok !== true) {
      const code = data.error ?? '';
      const credential = CREDENTIAL_CODES.has(code);
      const failed = (forWrite: boolean) => SlackApiError.platform(data, forWrite ? outcomeOfRefusal({ code, readable }) : undefined, credential);
      throw credential ? refusedToken(failed) : failed(write);
    }
    return data;
  }
}

/** What a status other than 200 says of a write. A 401 and any other refusal in the 4xx range mean Slack did not act; a 408 says the request timed out after it may have, and a status outside 4xx (a 2xx that is not 200, a 5xx the kit gave up on) does not say. */
function outcomeOfStatus(status: number): WriteOutcome {
  return status >= 400 && status < 500 && status !== 408 ? 'not_applied' : 'may_have_applied';
}

/** What an `ok: false` answer says of a write. An answer that is not JSON, one with no error code at all, or an error code Slack documents as possibly after some of the work, may have been applied; any other code is Slack refusing. */
function outcomeOfRefusal({ code, readable }: { code: string; readable: boolean }): WriteOutcome {
  return !readable || code === '' || MAY_HAVE_APPLIED_CODES.has(code) ? 'may_have_applied' : 'not_applied';
}

/** Slack's answer: JSON, or text that is not JSON and is then the error. */
function parseAnswer(text: string): { data: SlackAnswer | SlackFailure; readable: boolean } {
  let parsed: SlackAnswer | SlackFailure | null;
  try {
    parsed = JSON.parse(text);
  } catch {
    return { data: { ok: false, error: text }, readable: false };
  }
  return typeof parsed === 'object' && parsed !== null && !Array.isArray(parsed) ? { data: parsed, readable: true } : { data: { ok: false, error: text }, readable: false };
}

/** A connection's two clients over one host fetch. */
export class SlackAPIClient {
  /** For everything a run reads and writes. */
  readonly api: SlackWebApi;
  /** For a delivery's lookups: bounded by the operator's settings, and a
   *  rate-limited call fails at once. */
  readonly lookups: SlackWebApi;

  constructor({ token, baseUrl = DEFAULT_BASE_URL, fetch: hostFetch, lookup = DEFAULT_SLACK_LOOKUP_SETTINGS, calls = DEFAULT_SLACK_CALL_SETTINGS, retry, log }: SlackClientOptions) {
    this.api = new SlackWebApi({ token, baseUrl, fetch: hostFetch, cache: cacheFor('ordinary', token, baseUrl), failureTtlMs: 0, calls, retry, log });
    this.lookups = new SlackWebApi({
      token,
      baseUrl,
      fetch: hostFetch,
      cache: cacheFor('bounded', token, baseUrl),
      failureTtlMs: lookup.failureCacheMs,
      calls,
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
