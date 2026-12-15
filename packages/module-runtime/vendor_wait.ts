// How long a rate-limited vendor asked its caller to wait. Here, below both
// the engine and the module kit, so the kit's limits door and the engine's
// limiter (`throttleAfter`, movement-engine/public/limiter) read one parser.

const SECOND = 1000;

const MIN_WAIT_MS = 1 * SECOND;
const MAX_WAIT_MS = 120 * SECOND;

function clamp(ms: number): number {
  return Math.min(MAX_WAIT_MS, Math.max(MIN_WAIT_MS, Math.round(ms)));
}

/** A wait a vendor or a module names, as it names it: milliseconds (the limits door's
 *  `retryAfterMs`), seconds (a module answer's `retryAfter`), or a vendor's `Retry-After` header.
 *  The value is whatever arrived: this reader decides what it is. */
export type NamedWait = { ms: unknown } | { seconds: unknown } | { header: unknown };

/** What a named wait is: a length of time held to the bounds, no wait named (absent or null), or
 *  not a wait at all. */
export type NamedWaitRead = { kind: 'wait'; ms: number } | { kind: 'none' } | { kind: 'unreadable' };

/** An HTTP date, as RFC 2822 writes one (`Wed, 21 Oct 2015 07:28:00 GMT`): anything else
 *  `Date.parse` would take (`-1`, `2015`) is not a date a header names. */
const HTTP_DATE = /^(?:[A-Za-z]{3}, )?\d{1,2} [A-Za-z]{3} \d{4} \d{2}:\d{2}(?::\d{2})? (?:GMT|UT|UTC|[+-]\d{4})$/;

const NONE: NamedWaitRead = { kind: 'none' };
const UNREADABLE: NamedWaitRead = { kind: 'unreadable' };

function held(ms: number): NamedWaitRead {
  return { kind: 'wait', ms: clamp(ms) };
}

function readNumber(value: unknown, unit: number): NamedWaitRead {
  if (value === undefined || value === null) return NONE;
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? held(value * unit) : UNREADABLE;
}

/**
 * Every wait a vendor or a module names is read here: a number of at least 0, whole or not, or
 * for a header a date (one already past is the least wait), held to [1s, 120s]. Absent or null
 * names no wait. Anything else (a negative number, text that is not a number, a header that is
 * neither seconds nor a date, an object) is unreadable: the limits door answers a bad request,
 * and where nobody can be told (`namedWaitOrLeastMs`) it is logged and taken as the least wait.
 * The cases are engine-contracts' vendor-wait.json, which listen-fire's `named_wait_ms` is held to too.
 */
export function namedWait(named: NamedWait, now: number = Date.now()): NamedWaitRead {
  if ('ms' in named) return readNumber(named.ms, 1);
  if ('seconds' in named) return readNumber(named.seconds, SECOND);
  if (named.header === undefined || named.header === null) return NONE;
  if (typeof named.header !== 'string') return UNREADABLE;
  const text = named.header.trim();
  if (/^\d+(\.\d+)?$/.test(text)) return held(Number(text) * SECOND);
  const date = HTTP_DATE.test(text) ? Date.parse(text) : NaN;
  return Number.isNaN(date) ? UNREADABLE : held(date - now);
}

/** A named wait where nobody can be told it is not readable: said (`where` names the sender), and
 *  taken as the least wait, since the other side did ask for one. Undefined when none was named. */
export function namedWaitOrLeastMs(named: NamedWait, options: { where: string; now?: number }): number | undefined {
  const read = namedWait(named, options.now);
  if (read.kind === 'wait') return read.ms;
  if (read.kind === 'none') return undefined;
  console.warn(`${options.where}: a wait that cannot be read (${JSON.stringify(Object.values(named)[0])}), taken as the least wait, ${MIN_WAIT_MS / SECOND}s`);
  return MIN_WAIT_MS;
}

function readHeader(headers: unknown, name: string): string | undefined {
  if (!headers || typeof headers !== 'object') return undefined;
  if ('get' in headers && typeof headers.get === 'function') {
    const value: unknown = headers.get(name);
    return typeof value === 'string' ? value : undefined;
  }
  for (const [key, value] of Object.entries(headers)) {
    if (key.toLowerCase() === name && typeof value === 'string') return value;
  }
  return undefined;
}

function field(value: unknown, name: string): unknown {
  return typeof value === 'object' && value !== null ? Reflect.get(value, name) : undefined;
}

/**
 * Google's `google.rpc.RetryInfo` detail: `"retryDelay": "17s"` (or
 * `"17.5s"`) on the wire, `{ seconds: 17 }` in a decoded form. The genai SDK's
 * `ApiError` carries the JSON body only as text in its message.
 */
function fromRetryInfo(text: string): number | undefined {
  const quoted = /"retryDelay"\s*:\s*"(\d+(?:\.\d+)?)s"/.exec(text);
  if (quoted) return Number(quoted[1]) * SECOND;
  const object = /"retryDelay"\s*:\s*\{\s*"seconds"\s*:\s*"?(\d+)"?/.exec(text);
  return object ? Number(object[1]) * SECOND : undefined;
}

/**
 * How long the vendor asked a rate-limited caller to wait, or undefined when
 * it did not say. Read from `e.headers` (a plain object or `Headers`; a
 * `Response` is one) or `e.response.headers`, else Google's `RetryInfo` in an
 * error's message. Clamped to [1s, 120s] so a hostile or absurd value can
 * neither spin nor stall a caller. A `Retry-After` that cannot be read is
 * logged and taken as 1s (`namedWaitOrLeastMs`).
 */
export function vendorWaitMs(e: unknown, now: number = Date.now()): number | undefined {
  const header = readHeader(field(e, 'headers'), 'retry-after') ?? readHeader(field(field(e, 'response'), 'headers'), 'retry-after');
  if (header !== undefined) return namedWaitOrLeastMs({ header }, { where: 'Retry-After', now });

  const text = e instanceof Error ? e.message : undefined;
  const fromBody = text === undefined ? undefined : fromRetryInfo(text);
  return fromBody === undefined ? undefined : clamp(fromBody);
}

/** What a vendor reports of its own budget on a success. */
export interface VendorBudget {
  /** Calls (or tokens) the vendor says are left in its window. */
  remaining: number;
  /** Epoch ms when that window resets. */
  resetAt: number;
}

/** Each family of success headers: the remaining count, and when it resets. */
const BUDGET_FAMILIES = [
  { remaining: 'anthropic-ratelimit-requests-remaining', reset: 'anthropic-ratelimit-requests-reset' },
  { remaining: 'anthropic-ratelimit-tokens-remaining', reset: 'anthropic-ratelimit-tokens-reset' },
  { remaining: 'x-ratelimit-remaining-requests', reset: 'x-ratelimit-reset-requests' },
  { remaining: 'x-ratelimit-remaining-tokens', reset: 'x-ratelimit-reset-tokens' },
];

const DURATION_UNIT_MS: Record<string, number> = { ms: 1, s: SECOND, m: 60 * SECOND, h: 3600 * SECOND };

/** OpenAI's reset form: a Go-style duration, `"1s"`, `"6m0s"`, `"20ms"`. */
function fromDuration(text: string): number | undefined {
  const parts = [...text.matchAll(/(\d+(?:\.\d+)?)(ms|h|m|s)/g)];
  if (parts.length === 0 || parts.map((part) => part[0]).join('') !== text) return undefined;
  return parts.reduce((total, [, amount, unit]) => total + Number(amount) * (DURATION_UNIT_MS[unit] ?? 0), 0);
}

/** A reset as an epoch ms: an ISO timestamp (Anthropic), whole or fractional
 *  seconds from now, or a duration from now (OpenAI). */
function resetInstant(value: string, now: number): number | undefined {
  const text = value.trim();
  if (/^\d+(\.\d+)?$/.test(text)) return now + Number(text) * SECOND;
  const duration = fromDuration(text);
  if (duration !== undefined) return now + duration;
  const date = Date.parse(text);
  return Number.isNaN(date) ? undefined : date;
}

/**
 * The budget a vendor reported on a success, from its rate-limit headers
 * (`headers`: a plain object or `Headers`): Anthropic's
 * `anthropic-ratelimit-{requests,tokens}-{remaining,reset}` and OpenAI's
 * `x-ratelimit-{remaining,reset}-{requests,tokens}`. When several limits
 * report, the one that binds: an exhausted one (the latest reset among them),
 * else the least remaining. Undefined when no family gave both a count and a
 * reset. The reset is clamped to at most 120s ahead, as `vendorWaitMs` clamps
 * a wait.
 */
export function vendorBudget(headers: unknown, now: number = Date.now()): VendorBudget | undefined {
  const reports: VendorBudget[] = [];
  for (const family of BUDGET_FAMILIES) {
    const left = readHeader(headers, family.remaining)?.trim();
    const reset = readHeader(headers, family.reset);
    if (left === undefined || reset === undefined || !/^\d+$/.test(left)) continue;
    const resetAt = resetInstant(reset, now);
    if (resetAt === undefined) continue;
    reports.push({ remaining: Number(left), resetAt: Math.min(resetAt, now + MAX_WAIT_MS) });
  }
  const exhausted = reports.filter((report) => report.remaining === 0);
  if (exhausted.length > 0) return exhausted.reduce((latest, report) => (report.resetAt > latest.resetAt ? report : latest));
  return reports.reduce<VendorBudget | undefined>((least, report) => (least === undefined || report.remaining < least.remaining ? report : least), undefined);
}
