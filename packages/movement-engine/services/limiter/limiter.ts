// The limiter slot: what keeps a host's calls to modules and models inside
// the provider's limits (plans/cloud-native-2026-10-06/22_everywhere_plan.md,
// Henry 2026-10-18). The engine knows nothing of limits; the host asks the
// slot before each call to a module (the remote adapter) and each model
// request (@listen-fire/anthropic), and holds the call until it is granted.
//
// The contract (docs/contracts/limiter-slot.md) never waits: `acquire`
// answers granted (with a permit to release) or refused (with when to ask
// again), so a limiter shared by many hosts is just another module filling
// the slot. Every request carries the limits it is under, so no limiter reads
// a manifest. The built-in, `limiter=@builtin/memory`, keeps them in this process
// (`MemoryLimiter`); listen-fire's Rust one is the same (crates/lf/src/limiter.rs).

import { randomUUID } from 'node:crypto';
import { burstRefusal, type WireDeclaredLimitShape, type WireLimitScopeShape } from 'engine-contracts';
import { SlotRefusal } from 'module-runtime/module_wire/slot_answer';

import { type VendorBudget } from 'module-runtime/vendor_wait';

export { vendorBudget, vendorWaitMs, type VendorBudget } from 'module-runtime/vendor_wait';

/** One limit a request is under, resolved to the bucket it counts in. */
export interface LimitBucket {
  key: string;
  /** At most `calls` in any `perMs`, kept by a token bucket (`bucketOf`); the two go together. */
  calls?: number | null;
  perMs?: number | null;
  /** The bucket's size in calls, where the module declared one (`burstRefusal` in engine-contracts). */
  burst?: number | null;
  concurrent?: number | null;
}

/** Granted only when every bucket has room and `key` is not throttled, and
 *  then counted in all of them at once, so a refused call spends nothing. */
export interface LimitRequest {
  /** The caller's own identity: where a provider's throttle lands. */
  key: string;
  cost: number;
  limits: LimitBucket[];
  /** A permit never released lapses after this long. */
  holdMs: number;
}

export type LimitGrant = { granted: true; permit: string } | { granted: false; retryAt: string };

/** The slot's contract. No method waits. */
export interface Limiter {
  acquire(request: LimitRequest): Promise<LimitGrant>;
  release(permit: string): Promise<void>;
  /** The provider asked for no call on `key` before `until`. */
  throttle(input: { key: string; until: string }): Promise<void>;
  /** In this process only: `wait` resolves when a permit is released, so a
   *  waiter asks again before its `retryAt`; `stop` stops listening. */
  released?(): { wait: Promise<void>; stop(): void };
}

/** No call outlives a segment's wall clock (its default), so a permit its
 *  holder never released lapses then. */
export const HOLD_MS = 900_000;

/** Who a call is made as: what each scope counts it by. */
export interface Caller {
  module: string;
  install?: string;
  credential?: string;
  team: string;
}

/** Where a provider's throttle lands: the credential, else the install, else the module. */
export function throttleKey(caller: Caller): string {
  return `${caller.module}|throttle|${caller.credential ?? caller.install ?? ''}`;
}

function scopeValue(caller: Caller, scope: WireLimitScopeShape): string {
  switch (scope) {
    case 'module':
      return '';
    case 'team':
      return caller.team;
    case 'install':
      return caller.install ?? '';
    case 'credential':
      return caller.credential ?? caller.install ?? '';
  }
}

const DURATION = /^([1-9][0-9]*)(ms|s|m|h|d)$/;
const UNIT_MS = { ms: 1, s: 1_000, m: 60_000, h: 3_600_000, d: 86_400_000 } as const;

/** `500ms`, `10s`, `1m`, `1h`, `1d` (`WireLimitDuration`). */
export function durationMs(text: string): number | undefined {
  const match = DURATION.exec(text);
  if (match === null) return undefined;
  const unit = match[2];
  if (unit !== 'ms' && unit !== 's' && unit !== 'm' && unit !== 'h' && unit !== 'd') return undefined;
  return Number(match[1]) * UNIT_MS[unit];
}

/** The request for one call by `caller` under its module's declared `limits`. */
export function limitRequest(caller: Caller, limits: readonly WireDeclaredLimitShape[], cost = 1): LimitRequest {
  return {
    key: throttleKey(caller),
    cost,
    holdMs: HOLD_MS,
    limits: limits.map((limit, index) => {
      const perMs = limit.per !== undefined ? durationMs(limit.per) : undefined;
      return {
        // The index keeps two limits on one scope (per minute, per day) apart.
        key: `${caller.module}|${limit.scope}|${scopeValue(caller, limit.scope)}|${index}`,
        ...(limit.calls !== undefined && perMs !== undefined ? { calls: limit.calls, perMs } : {}),
        ...(limit.burst !== undefined ? { burst: limit.burst } : {}),
        ...(limit.concurrent !== undefined ? { concurrent: limit.concurrent } : {}),
      };
    }),
  };
}

/** A granted call: release it when the call is done. */
export interface Held {
  release(): Promise<void>;
}

/** Acquire `request` from `limiter`, waiting in this process while it is refused. */
export async function acquireOrWait(limiter: Limiter, request: LimitRequest): Promise<Held> {
  for (;;) {
    // Listening before asking, so a release between the refusal and the wait still wakes it.
    const released = limiter.released?.();
    const grant = await limiter.acquire(request);
    if (grant.granted) {
      released?.stop();
      const { permit } = grant;
      return { release: () => limiter.release(permit) };
    }
    // THE PAUSE SEAM (CONCERNS.md, r-limits): a host that parks a segment on
    // a limit (park reason `limit`, woken at `retryAt`) would hand the run
    // back here instead of holding it in process. Today the host waits.
    const waitMs = Math.max(0, Date.parse(grant.retryAt) - Date.now());
    let timer: NodeJS.Timeout | undefined;
    const timeout = new Promise<void>((resolve) => (timer = setTimeout(resolve, waitMs)));
    await (released !== undefined ? Promise.race([timeout, released.wait]) : timeout);
    clearTimeout(timer);
    released?.stop();
  }
}

/** Run `call` once `limiter` grants `request`; its permit released after. */
export async function limited<T>(limiter: Limiter, request: LimitRequest, call: () => Promise<T>): Promise<T> {
  const held = await acquireOrWait(limiter, request);
  try {
    return await call();
  } finally {
    await held.release();
  }
}

/** A vendor's "wait `waitMs`" (`vendorWaitMs`, or the caller's default) as a
 *  throttle on `caller`'s key: every call made as that caller, by any host
 *  sharing `limiter`, is refused until then, and `acquireOrWait` waits it out. */
export async function throttleAfter(limiter: Limiter, caller: Caller, waitMs: number, now: number = Date.now()): Promise<void> {
  await limiter.throttle({ key: throttleKey(caller), until: new Date(now + waitMs).toISOString() });
}

/** A vendor's budget reported on a success (`vendorBudget`), taken early: a
 *  vendor out of budget (`remaining` 0) closes the caller's key until it
 *  resets, as its 429 would, so the next call waits rather than earning one.
 *  A count above zero changes nothing. The bucket the limiter keeps is the
 *  module's declared budget, which the module's author set on purpose; the
 *  vendor's count is advisory (shared with other clients of the same key,
 *  stale by the time it is read), so it is never used to reshape that bucket. */
export async function budgetAfter(limiter: Limiter, caller: Caller, budget: VendorBudget | undefined, now: number = Date.now()): Promise<void> {
  if (budget === undefined || budget.remaining > 0 || budget.resetAt <= now) return;
  await throttleAfter(limiter, caller, budget.resetAt - now, now);
}

// ── The slot this process's calls ask ───────────────────────────────────────

let slot: Limiter | undefined;

/** The limiter filling the slot: the built-in until a host installs another. */
export function limiterSlot(): Limiter {
  slot ??= new MemoryLimiter();
  return slot;
}

export function installLimiter(limiter: Limiter): void {
  slot = limiter;
}

// ── The token bucket ────────────────────────────────────────────────────────

/** The share of a declared `calls` left unused: margin for the vendor's clock
 *  and the network's delay. */
export const HEADROOM = 0.05;
/** The share of the usable calls that may go at once, where a limit declares no `burst`. */
export const BURST_SHARE = 0.25;
/** A refusal's `retryAt` comes up to this share of its wait later, at random,
 *  so the callers it refused do not all ask again at one instant. */
export const RETRY_SPREAD = 0.1;

/** A declared rate's bucket: what may go at once, what refills over one window, and so how fast. */
export interface BucketSize {
  bucket: number;
  refill: number;
  ratePerMs: number;
}

/** The bucket of "`calls` per `perMs`" (docs/contracts/limiter-slot.md),
 *  the same in every limiter: 95% of `calls` are usable; the bucket is
 *  `burst`, else a quarter of them, and at least one token, or a call costing
 *  one could never pass; the rest refill over each `perMs`, at least one, so
 *  a limit always refills. A window of `perMs` then passes fewer than the
 *  bucket plus the refill, which is never more than `calls`. Fractions are kept. */
export function bucketOf(rate: { calls: number; perMs: number; burst?: number | null }): BucketSize {
  const usable = rate.calls - rate.calls * HEADROOM;
  const bucket = rate.burst ?? Math.max(1, usable * BURST_SHARE);
  const refill = Math.max(usable - bucket, 1);
  return { bucket, refill, ratePerMs: refill / rate.perMs };
}

/** The instant a refusal names: the earliest a grant could come, moved later
 *  by `random` (in [0, 1)) of RETRY_SPREAD of the wait, rounded up to the
 *  millisecond so it is never early, and at least a millisecond on: a token
 *  short by a rounding error would otherwise name the instant it was asked,
 *  and its caller would ask again at once, for ever on a clock that stands still. */
function spreadRetryAt({ earliest, now, random }: { earliest: number; now: number; random: number }): number {
  return Math.max(now + 1, Math.ceil(earliest + random * RETRY_SPREAD * Math.max(0, earliest - now)));
}

/** The numbers a limiter counts in are whole numbers a float holds exactly,
 *  above 0: a `calls` of 0 would grant one a window, a `perMs` of 0 never
 *  refuse, a negative `cost` refill the bucket. */
const WHOLE_NUMBER = `expected a whole number from 1 to ${Number.MAX_SAFE_INTEGER}`;

/** A limit as the limiter keeps it: a null on the wire is an absent field. */
interface KeptLimit {
  key: string;
  rate?: { calls: number; perMs: number; burst?: number };
  concurrent?: number;
}

function badRequest(message: string): SlotRefusal {
  return new SlotRefusal('bad_request', `limiter.acquire: ${message}`);
}

function wholeNumber(field: string, value: number | null | undefined): number | undefined {
  if (value === undefined || value === null) return undefined;
  if (!Number.isSafeInteger(value) || value < 1) throw badRequest(`${field}: ${WHOLE_NUMBER}`);
  return value;
}

/** The limits a limiter can keep, or `bad_request`: a cost and every `calls`,
 *  `perMs` and `concurrent` a whole number above 0, `calls` and `perMs`
 *  together, each bucket named once, and each `burst` within `burstRefusal`'s
 *  rule. The same texts as the Rust limiter's (`check_request`). */
function readRequest(request: LimitRequest): KeptLimit[] {
  if (wholeNumber('cost', request.cost) === undefined) throw badRequest(`cost: ${WHOLE_NUMBER}`);
  const seen = new Set<string>();
  const limits = request.limits.map((limit, i): KeptLimit => {
    const at = `limits[${i}]`;
    // A request from another process is read, not trusted to its type.
    if (typeof limit.key !== 'string') throw badRequest(`${at}.key: expected a string`);
    if (seen.has(limit.key)) throw badRequest(`${at}.key: ${JSON.stringify(limit.key)} is named twice`);
    seen.add(limit.key);
    const calls = wholeNumber(`${at}.calls`, limit.calls);
    const perMs = wholeNumber(`${at}.perMs`, limit.perMs);
    const concurrent = wholeNumber(`${at}.concurrent`, limit.concurrent);
    if ((calls === undefined) !== (perMs === undefined)) throw badRequest(`${at}: calls and perMs go together`);
    const burst = limit.burst ?? undefined;
    const refusal = burstRefusal({ calls, burst });
    if (refusal !== undefined) throw badRequest(`${at}.${refusal}`);
    return {
      key: limit.key,
      ...(calls !== undefined && perMs !== undefined ? { rate: { calls, perMs, ...(burst !== undefined ? { burst } : {}) } } : {}),
      ...(concurrent !== undefined ? { concurrent } : {}),
    };
  });
  if (wholeNumber('holdMs', request.holdMs) === undefined) throw badRequest(`holdMs: ${WHOLE_NUMBER}`);
  return limits;
}

/** What a bucket holds when its key's hold has ended: at most one token, and what a
 *  steady refill since the hold's end has made, so the one retry the vendor invited goes at
 *  once and the rest at the steady rate. A minimum with what the bucket holds anyway, so a hold
 *  never creates a token. The same in every limiter (docs/contracts/limiter-slot.md). */
function capAfterHold({ tokens, ratePerMs, until, now }: { tokens: number; ratePerMs: number; until: number | undefined; now: number }): number {
  if (until === undefined || until > now) return tokens;
  return Math.min(tokens, 1 + ratePerMs * (now - until));
}

// ── limiter=@builtin/memory ────────────────────────────────────────────────

/** A hold is kept this long after it ends, then forgotten, so a process that sees many keys
 *  held over its life does not keep them all. The cap fades once a bucket has refilled from one
 *  token, which a week covers for every limit but a bucket nearly the size of `calls` refilling
 *  over days; a bucket's size is not known where holds are kept, so a fixed time stands in. */
export const FORGET_HOLD_MS = 7 * 86_400_000;

/** How soon a call refused for concurrency asks again, if no release wakes
 *  it first (a permit lapsing frees a place with no release). */
const CONCURRENCY_RECHECK_MS = 1_000;

interface BucketState {
  /** A rate's tokens as of `at`; none until the first grant under a rate, when the bucket is full. */
  tokens?: number;
  /** The latest instant the tokens were reckoned at: a clock gone back refills nothing. */
  at: number;
  held: number;
}

export interface MemoryLimiterOptions {
  /** The clock, in epoch milliseconds. */
  now?: () => number;
  /** A number in [0, 1): how far into RETRY_SPREAD a refusal's `retryAt` goes. */
  random?: () => number;
}

/** The limits kept in this process: each `calls`/`perMs` limit's token
 *  bucket, a count of held permits per `concurrent` one, and the throttles
 *  providers reported. */
export class MemoryLimiter implements Limiter {
  private readonly buckets = new Map<string, BucketState>();
  private readonly permits = new Map<string, { holds: string[]; lapsesAt: number }>();
  private readonly throttles = new Map<string, number>();
  private readonly waiters = new Set<() => void>();
  private readonly now: () => number;
  private readonly random: () => number;

  constructor(options: MemoryLimiterOptions = {}) {
    // Read at each call, not bound here: a test may start its fake clock after the limiter is built.
    this.now = options.now ?? (() => Date.now());
    this.random = options.random ?? Math.random;
  }

  async acquire(request: LimitRequest): Promise<LimitGrant> {
    const limits = readRequest(request);
    const now = this.now();
    this.lapsePermits(now);
    let earliest: number | undefined;
    const later = (at: number) => (earliest = earliest === undefined ? at : Math.max(earliest, at));
    this.forgetOldHolds(now);
    // Kept after it ends, until forgotten: the next acquire caps each bucket (`capAfterHold`).
    const until = this.throttles.get(request.key);
    if (until !== undefined && until > now) later(until);
    const spends: Array<{ state: BucketState; tokens: number; at: number }> = [];
    for (const limit of limits) {
      const state = this.bucket(limit.key, now);
      if (limit.rate !== undefined) {
        const { bucket, ratePerMs } = bucketOf(limit.rate);
        const at = Math.max(state.at, now);
        const refilled = Math.min(bucket, (state.tokens ?? bucket) + ratePerMs * Math.max(0, now - state.at));
        const tokens = capAfterHold({ tokens: refilled, ratePerMs, until, now });
        // A call costing more than the bucket waits for a full one, and empties it.
        const need = Math.min(request.cost, bucket);
        if (tokens < need) later(at + (need - tokens) / ratePerMs);
        spends.push({ state, tokens: tokens - need, at });
      }
      if (limit.concurrent !== undefined && state.held >= limit.concurrent) {
        later(Math.min(this.soonestLapse(limit.key), now + CONCURRENCY_RECHECK_MS));
      }
    }
    if (earliest !== undefined) return { granted: false, retryAt: new Date(spreadRetryAt({ earliest, now, random: this.random() })).toISOString() };
    for (const { state, tokens, at } of spends) {
      state.tokens = tokens;
      state.at = at;
    }
    const holds: string[] = [];
    for (const limit of limits) {
      if (limit.concurrent === undefined) continue;
      this.bucket(limit.key, now).held += 1;
      holds.push(limit.key);
    }
    const permit = randomUUID();
    if (holds.length > 0) this.permits.set(permit, { holds, lapsesAt: now + request.holdMs });
    return { granted: true, permit };
  }

  async release(permit: string): Promise<void> {
    if (this.free(permit)) this.wake();
  }

  async throttle({ key, until }: { key: string; until: string }): Promise<void> {
    const at = Date.parse(until);
    if (!Number.isFinite(at)) throw new Error(`throttle until ${JSON.stringify(until)}: not an instant`);
    this.throttles.set(key, Math.max(this.throttles.get(key) ?? at, at));
  }

  holdsKept(): number {
    return this.throttles.size;
  }

  released(): { wait: Promise<void>; stop(): void } {
    let wake: () => void = () => {};
    const wait = new Promise<void>((resolve) => (wake = resolve));
    this.waiters.add(wake);
    return { wait, stop: () => this.waiters.delete(wake) };
  }

  private forgetOldHolds(now: number): void {
    for (const [key, until] of this.throttles) {
      if (until + FORGET_HOLD_MS <= now) this.throttles.delete(key);
    }
  }

  private bucket(key: string, now: number): BucketState {
    let bucket = this.buckets.get(key);
    if (bucket === undefined) {
      bucket = { at: now, held: 0 };
      this.buckets.set(key, bucket);
    }
    return bucket;
  }

  /** The soonest lapse of a permit holding a place in `key`'s bucket. */
  private soonestLapse(key: string): number {
    let soonest = Infinity;
    for (const permit of this.permits.values()) {
      if (permit.holds.includes(key)) soonest = Math.min(soonest, permit.lapsesAt);
    }
    return soonest;
  }

  private lapsePermits(now: number): void {
    let lapsed = false;
    for (const [id, permit] of this.permits) {
      if (permit.lapsesAt <= now) lapsed = this.free(id) || lapsed;
    }
    if (lapsed) this.wake();
  }

  private free(id: string): boolean {
    const permit = this.permits.get(id);
    if (permit === undefined) return false;
    this.permits.delete(id);
    for (const key of permit.holds) {
      const bucket = this.buckets.get(key);
      if (bucket !== undefined) bucket.held = Math.max(0, bucket.held - 1);
    }
    return true;
  }

  private wake(): void {
    const waiters = [...this.waiters];
    this.waiters.clear();
    for (const wake of waiters) wake();
  }
}
