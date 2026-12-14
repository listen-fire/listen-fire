// The in-process limiter (`limiter=@builtin/memory`) held to the contract every
// limiter is held to (contract.ts), the bucket's sizes every limiter shares
// (engine-contracts/conformance/limiter-buckets.json, which the Rust host's
// tests read too), its token bucket on a clock of the test's own, and the
// in-process wait over it.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { burstRefusal, WireDeclaredLimit } from 'engine-contracts';

import { limiterContractCases, limiterRefusedRequests, sentAsIs, type RefusedRequest } from '../contract';
import { acquireOrWait, bucketOf, FORGET_HOLD_MS, limitRequest, MemoryLimiter, type Limiter, type LimitGrant, type LimitRequest } from '../limiter';

interface Sizes {
  sizes: Array<{ calls: number; perMs: number; burst?: number; bucket: number; refill: number; mostInWindow: number }>;
  bursts: Array<{ calls: number; burst: number; refused: boolean }>;
}

const SIZES: Sizes = JSON.parse(readFileSync(join(__dirname, '../../../../engine-contracts/conformance/limiter-buckets.json'), 'utf8'));

/** A limiter on a clock the test moves, with no random delay unless given one. */
function onClock(random: () => number = () => 0): { limiter: MemoryLimiter; at(ms: number): void } {
  let now = 0;
  return { limiter: new MemoryLimiter({ now: () => now, random }), at: (ms) => (now = ms) };
}

function ask(rate: { calls?: number; perMs?: number; burst?: number; concurrent?: number }, extra: Partial<LimitRequest> = {}): LimitRequest {
  return { key: 'caller', cost: 1, holdMs: 900_000, limits: [{ key: 'bucket', ...rate }], ...extra };
}

function retryAt(grant: LimitGrant): number {
  if (grant.granted) throw new Error('expected a refusal, got a grant');
  return Date.parse(grant.retryAt);
}

/** Runs `run` on jest's fake clock, so the ten window case's twenty seconds pass at once. */
async function inVirtualTime(run: () => Promise<void>): Promise<void> {
  jest.useFakeTimers({ now: Date.parse('2026-12-14T12:00:00Z') });
  try {
    const done: { outcome?: { error: unknown } | { error?: undefined } } = {};
    run().then(
      () => (done.outcome = {}),
      (error: unknown) => (done.outcome = { error }),
    );
    for (let step = 0; step < 40_000 && done.outcome === undefined; step++) await jest.advanceTimersByTimeAsync(5);
    if (done.outcome === undefined) throw new Error('the case did not finish in 200 s of virtual time');
    if (done.outcome.error !== undefined) throw done.outcome.error;
  } finally {
    jest.useRealTimers();
  }
}

/** A limiter that counts "10 per 2 s" over 1.7 s: it passes ten calls in a window of two seconds. */
class QuickLimiter extends MemoryLimiter {
  override acquire(request: LimitRequest): Promise<LimitGrant> {
    const quick = (perMs: number | null | undefined) => (typeof perMs === 'number' ? perMs * 0.85 : perMs);
    return super.acquire({ ...request, limits: request.limits.map((limit) => ({ ...limit, perMs: quick(limit.perMs) })) });
  }
}

/** A limiter a wire away: each answer comes 40 ms after its request. */
class FarLimiter extends MemoryLimiter {
  override async acquire(request: LimitRequest): Promise<LimitGrant> {
    await new Promise((resolve) => setTimeout(resolve, 40));
    return super.acquire(request);
  }
}

/** A limiter that grants its first bucket, then refuses every call, each time naming an instant 50 ms on. */
class StalledLimiter extends MemoryLimiter {
  private stalled = false;
  override async acquire(request: LimitRequest): Promise<LimitGrant> {
    if (!this.stalled) {
      const grant = await super.acquire(request);
      if (grant.granted) return grant;
      this.stalled = true;
    }
    return { granted: false, retryAt: new Date(Date.now() + 50).toISOString() };
  }
}

/** A limiter that counts every rate over twice its window: half the rate. */
class HalfRateLimiter extends MemoryLimiter {
  override acquire(request: LimitRequest): Promise<LimitGrant> {
    const slow = (perMs: number | null | undefined) => (typeof perMs === 'number' ? perMs * 2 : perMs);
    return super.acquire({ ...request, limits: request.limits.map((limit) => ({ ...limit, perMs: slow(limit.perMs) })) });
  }
}

/** A limiter whose refusals name an instant an hour late. */
class HourLimiter extends MemoryLimiter {
  override async acquire(request: LimitRequest): Promise<LimitGrant> {
    const grant = await super.acquire(request);
    return grant.granted ? grant : { granted: false, retryAt: new Date(Date.parse(grant.retryAt) + 3_600_000).toISOString() };
  }
}

/** A limiter whose refusals name an instant a year late (LIMITER-ATTACK.md finding 8): its callers
 *  stop asking, so it grants nothing after its first refusal. */
class YearLimiter extends MemoryLimiter {
  override async acquire(request: LimitRequest): Promise<LimitGrant> {
    const grant = await super.acquire(request);
    return grant.granted ? grant : { granted: false, retryAt: new Date(Date.parse(grant.retryAt) + 365 * 86_400_000).toISOString() };
  }
}

/** A limiter that takes a bucket after a hold as it stood at its last grant, at most one token, from the hold's end:
 *  the rule the cap replaced. It keeps rate limits and holds only. */
class AnchoredLimiter implements Limiter {
  private readonly buckets = new Map<string, { tokens: number; at: number }>();
  private readonly holds = new Map<string, number>();

  async acquire(request: LimitRequest): Promise<LimitGrant> {
    const now = Date.now();
    const until = this.holds.get(request.key);
    if (until !== undefined && until > now) return { granted: false, retryAt: new Date(until).toISOString() };
    let wait = 0;
    const spends: Array<{ key: string; tokens: number }> = [];
    for (const limit of request.limits) {
      if (limit.calls === undefined || limit.calls === null || limit.perMs === undefined || limit.perMs === null) continue;
      const { bucket, ratePerMs } = bucketOf({ calls: limit.calls, perMs: limit.perMs, burst: limit.burst });
      const kept = this.buckets.get(limit.key) ?? { tokens: bucket, at: now };
      const anchored = until !== undefined && until > kept.at;
      const tokens = Math.min(bucket, (anchored ? Math.min(1, kept.tokens) : kept.tokens) + ratePerMs * (now - (anchored ? until : kept.at)));
      if (tokens < 1) wait = Math.max(wait, (1 - tokens) / ratePerMs);
      spends.push({ key: limit.key, tokens: tokens - 1 });
    }
    if (wait > 0) return { granted: false, retryAt: new Date(now + Math.ceil(wait)).toISOString() };
    for (const { key, tokens } of spends) this.buckets.set(key, { tokens, at: now });
    return { granted: true, permit: 'permit' };
  }

  async release(): Promise<void> {}

  async throttle({ key, until }: { key: string; until: string }): Promise<void> {
    this.holds.set(key, Math.max(this.holds.get(key) ?? 0, Date.parse(until)));
  }

  released(): { wait: Promise<void>; stop(): void } {
    return { wait: new Promise(() => {}), stop: () => {} };
  }
}

/** A limiter that refuses during a hold and then takes no notice of it: no cap. */
class UncappedLimiter extends MemoryLimiter {
  private readonly holds = new Map<string, number>();

  override async acquire(request: LimitRequest): Promise<LimitGrant> {
    const until = this.holds.get(request.key);
    if (until !== undefined && until > Date.now()) return { granted: false, retryAt: new Date(until).toISOString() };
    return super.acquire(request);
  }

  override async throttle({ key, until }: { key: string; until: string }): Promise<void> {
    this.holds.set(key, Math.max(this.holds.get(key) ?? 0, Date.parse(until)));
  }
}

const TEN_WINDOWS = 'no window of a rate limit passes more than its calls, and callers retrying get the bucket plus the refill';

function contractCase(name: string): (limiter: Limiter) => Promise<void> {
  const found = limiterContractCases.find((candidate) => candidate.name === name);
  if (found === undefined) throw new Error(`no contract case "${name}"`);
  return (limiter) => found.run(limiter);
}

/** Callers asking as fast as each refusal allows, from `from` until `to`: the instants granted. */
async function greedy(options: { limiter: MemoryLimiter; at(ms: number): void; request: LimitRequest; from: number; to: number; callers: number }): Promise<number[]> {
  const callers = Array.from({ length: options.callers }, () => options.from);
  const grants: number[] = [];
  for (;;) {
    const next = Math.min(...callers);
    if (next >= options.to) return grants;
    const caller = callers.indexOf(next);
    options.at(next);
    const grant = await options.limiter.acquire(options.request);
    if (grant.granted) grants.push(next);
    else callers[caller] = retryAt(grant);
  }
}

describe('MemoryLimiter', () => {
  // In virtual time: the cases sleep against the clock, and in real time a loaded machine moved
  // their measured instants (two failed once beside a build). The wire limiters run them in real
  // time in apps/cli.
  for (const contractCase of limiterContractCases) {
    it(contractCase.name, () => inVirtualTime(() => contractCase.run(new MemoryLimiter({ random: () => 0 }))));
  }

  it('sizes every bucket in the shared table as the table says', () => {
    for (const size of SIZES.sizes) {
      const { bucket, refill, ratePerMs } = bucketOf(size);
      expect({ calls: size.calls, burst: size.burst, bucket, refill }).toEqual({ calls: size.calls, burst: size.burst, bucket: expect.closeTo(size.bucket, 9), refill: expect.closeTo(size.refill, 9) });
      expect(ratePerMs).toBeCloseTo(size.refill / size.perMs, 12);
      expect(Math.ceil(bucket + refill) - 1).toBe(size.mostInWindow);
    }
  });

  it('refuses a burst as the shared table says, in the manifest and in the limiter', async () => {
    for (const { calls, burst, refused } of SIZES.bursts) {
      expect({ calls, burst, refused: burstRefusal({ calls, burst }) !== undefined }).toEqual({ calls, burst, refused });
      expect({ calls, burst, refused: !WireDeclaredLimit.safeParse({ scope: 'module', calls, per: '1m', burst }).success }).toEqual({ calls, burst, refused });
      const answer = new MemoryLimiter().acquire(ask({ calls, perMs: 60_000, burst }));
      await (refused ? expect(answer).rejects.toMatchObject({ code: 'bad_request' }) : expect(answer).resolves.toMatchObject({ granted: true }));
    }
    expect(WireDeclaredLimit.safeParse({ scope: 'module', concurrent: 1, burst: 1 }).success).toBe(false);
  });

  it('grants the first calls at once up to the bucket, then refuses until a token refills', async () => {
    const { limiter } = onClock();
    // 900 a minute: a bucket of 213.75, refilled 641.25 a minute.
    for (let i = 0; i < 213; i++) expect(await limiter.acquire(ask({ calls: 900, perMs: 60_000 }))).toMatchObject({ granted: true });
    // Three quarters of a token are left; the last quarter takes 0.25 / (641.25 / 60,000) = 23.4 ms, rounded up.
    expect(retryAt(await limiter.acquire(ask({ calls: 900, perMs: 60_000 })))).toBe(24);
  });

  it('passes at most 9 calls in any 2 s of "10 per 2 s", and the bucket plus the refill over ten windows, with callers retrying', async () => {
    for (const random of [() => 0, () => 0.5, () => 0.999]) {
      const { limiter, at } = onClock(random);
      const rate = { calls: 10, perMs: 2_000 };
      const { bucket, refill } = bucketOf(rate);
      const callers = [0, 0, 0];
      const grants: number[] = [];
      for (;;) {
        const next = Math.min(...callers);
        if (next >= 10 * rate.perMs) break;
        const caller = callers.indexOf(next);
        at(next);
        const grant = await limiter.acquire(ask(rate, { key: `caller${caller}` }));
        if (grant.granted) grants.push(next);
        else callers[caller] = retryAt(grant);
      }
      const fullest = Math.max(...grants.map((from) => grants.filter((t) => t >= from && t < from + rate.perMs).length));
      expect(fullest).toBeLessThanOrEqual(9);
      expect(grants.length).toBeGreaterThanOrEqual(bucket + refill * 10 - 1);
      expect(grants.length).toBeLessThanOrEqual(bucket + refill * 10);
    }
  });

  it('a call costing more than the bucket waits for a full bucket, and empties it', async () => {
    const { limiter, at } = onClock();
    // 20 per 6 s: a bucket of 4.75, one token back every 421.05 ms.
    const rate = { calls: 20, perMs: 6_000 };
    expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: true });
    expect(retryAt(await limiter.acquire(ask(rate, { cost: 50 })))).toBe(422);
    at(422);
    expect(await limiter.acquire(ask(rate, { cost: 50 }))).toMatchObject({ granted: true });
    expect(retryAt(await limiter.acquire(ask(rate)))).toBe(844);
  });

  it('a limit with a rate and a concurrency part: a refusal for the place spends no token, and the rate refuses once the tokens are spent', async () => {
    const { limiter } = onClock();
    // 10 a minute and one at once: a bucket of 2.375, refilled 7.125 a minute.
    const both = { calls: 10, perMs: 60_000, concurrent: 1 };
    const first = await limiter.acquire(ask(both));
    if (!first.granted) throw new Error('first refused');
    expect(retryAt(await limiter.acquire(ask(both)))).toBe(1_000);
    await limiter.release(first.permit);
    const second = await limiter.acquire(ask(both));
    if (!second.granted) throw new Error('second refused');
    await limiter.release(second.permit);
    // 0.625 of a token short: 0.625 / (7.125 / 60,000) = 5,263.2 ms.
    expect(retryAt(await limiter.acquire(ask(both)))).toBe(5_264);
  });

  it('a hold set while the bucket is nearly empty still lets one call through at its end, for the bucket refilled meanwhile', async () => {
    const { limiter, at } = onClock();
    // 20 per 6 s: a bucket of 4.75; four calls leave 0.75, and a token refills every 421.05 ms.
    const rate = { calls: 20, perMs: 6_000 };
    for (let i = 0; i < 4; i++) expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: true });
    await limiter.throttle({ key: 'caller', until: new Date(3_000).toISOString() });
    at(1_000);
    expect(retryAt(await limiter.acquire(ask(rate)))).toBe(3_000);
    // At the hold's end the bucket has refilled to 4.75, and the hold caps it at 1 + 0.
    at(3_000);
    expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: true });
    expect(retryAt(await limiter.acquire(ask(rate)))).toBe(3_422);
  });

  it('an idle full bucket and then a short hold: one grant at the hold\'s end, not zero', async () => {
    const { limiter, at } = onClock();
    // "10 a second": a bucket of 2.375, 7.125 refilled a second. Two calls leave 0.375, then ten idle seconds.
    const rate = { calls: 10, perMs: 1_000 };
    for (let i = 0; i < 2; i++) expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: true });
    at(10_000);
    await limiter.throttle({ key: 'caller', until: new Date(10_050).toISOString() });
    expect(retryAt(await limiter.acquire(ask(rate)))).toBe(10_050);
    at(10_050);
    expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: true });
    // One token, and 7.125 a second from then: the next one is 140.35 ms on.
    expect(retryAt(await limiter.acquire(ask(rate)))).toBe(10_191);
  });

  it('holds every 100 ms for 3 s on "10 a second", with no grant between, leave a grant possible at the end', async () => {
    const { limiter, at } = onClock();
    const rate = { calls: 10, perMs: 1_000 };
    for (let i = 0; i < 2; i++) expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: true });
    for (let t = 0; t < 3_000; t += 100) {
      at(t);
      await limiter.throttle({ key: 'caller', until: new Date(t + 100).toISOString() });
      expect(retryAt(await limiter.acquire(ask(rate)))).toBe(t + 100);
    }
    at(3_000);
    expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: true });
    expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: false });
  });

  it('a shared bucket: after A\'s hold ends and B is granted once, A asks as fast as it can and gets one plus the refill, not the bucket', async () => {
    const { limiter, at } = onClock();
    // One bucket of "900 a minute" (213.75, 10.6875 a second) named by two callers.
    const named = (key: string): LimitRequest => ({ key, cost: 1, holdMs: 900_000, limits: [{ key: 'shared', calls: 900, perMs: 60_000 }] });
    for (let i = 0; i < 50; i++) expect(await limiter.acquire(named('B'))).toMatchObject({ granted: true });
    await limiter.throttle({ key: 'A', until: new Date(60_000).toISOString() });
    at(60_000);
    expect(await limiter.acquire(named('B'))).toMatchObject({ granted: true });
    const grants = await greedy({ limiter, at, request: named('A'), from: 60_000, to: 120_000, callers: 8 });
    expect(grants[0]).toBe(60_000);
    expect(grants.filter((t) => t < 61_000)).toHaveLength(11);
    expect(grants).toHaveLength(642);
  });

  it('a hold never raises the tokens a bucket holds: the answer at its end is the one it would give with no hold', async () => {
    const held = onClock();
    const free = onClock();
    // 20 per 6 s: four calls leave 0.75; at 100 ms the bucket holds 0.9875, short of a token.
    const rate = { calls: 20, perMs: 6_000 };
    for (const { limiter } of [held, free]) {
      for (let i = 0; i < 4; i++) expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: true });
    }
    await held.limiter.throttle({ key: 'caller', until: new Date(100).toISOString() });
    held.at(100);
    free.at(100);
    expect(retryAt(await held.limiter.acquire(ask(rate)))).toBe(106);
    expect(retryAt(await free.limiter.acquire(ask(rate)))).toBe(106);
  });

  it('a hold long past changes nothing: the bucket is whole again (pins the bound only; passes without the cap)', async () => {
    const { limiter, at } = onClock();
    const request = ask({ calls: 900, perMs: 60_000 });
    await limiter.throttle({ key: 'caller', until: new Date(0).toISOString() });
    at(60_000);
    let grants = 0;
    while ((await limiter.acquire(request)).granted) grants++;
    expect(grants).toBe(213);
  });

  it('forgets a hold a week after it ends, and not before', async () => {
    const { limiter, at } = onClock();
    const request = ask({ calls: 900, perMs: 60_000 });
    await limiter.throttle({ key: 'caller', until: new Date(1_000).toISOString() });
    await limiter.throttle({ key: 'other', until: new Date(2_000).toISOString() });
    at(1_000 + FORGET_HOLD_MS - 1);
    await limiter.acquire(request);
    expect(limiter.holdsKept()).toBe(2);
    at(1_000 + FORGET_HOLD_MS);
    await limiter.acquire(request);
    expect(limiter.holdsKept()).toBe(1);
    at(2_000 + FORGET_HOLD_MS);
    await limiter.acquire(request);
    expect(limiter.holdsKept()).toBe(0);
  });

  it('after a hold on "900 a minute" ends, the first second grants one plus a second of refill (11), not the bucket (213)', async () => {
    const { limiter, at } = onClock();
    // 900 a minute: a bucket of 213.75, refilled 641.25 a minute, 10.6875 a second.
    const request = ask({ calls: 900, perMs: 60_000 });
    for (let i = 0; i < 50; i++) expect(await limiter.acquire(request)).toMatchObject({ granted: true });
    await limiter.throttle({ key: 'caller', until: new Date(60_000).toISOString() });
    const grants = await greedy({ limiter, at, request, from: 1_000, to: 120_000, callers: 8 });
    expect(grants[0]).toBe(60_000);
    // One token at the end of the hold, then one every 93.57 ms: 1 + 10.6875 in the first second, so 11.
    expect(grants.filter((t) => t < 61_000)).toHaveLength(11);
    // And the first minute: 1 + 641.25, so 642.
    expect(grants.filter((t) => t < 120_000)).toHaveLength(642);
  });

  it('many short holds in a row never raise the total over any window\'s bound (pins the bound only; passes without the cap)', async () => {
    for (const random of [() => 0, () => 0.5]) {
      const { limiter, at } = onClock(random);
      // "10 per 2 s": a bucket of 2.375, refilled 7.125 every 2 s; no 2 s may pass 9.
      const rate = { calls: 10, perMs: 2_000 };
      const { bucket, refill } = bucketOf(rate);
      const callers = [0, 0, 0];
      const grants: number[] = [];
      let nextHold = 0;
      for (;;) {
        const next = Math.min(...callers, nextHold);
        if (next >= 20 * rate.perMs) break;
        at(next);
        if (next === nextHold) {
          // A hold of 1 to 60 ms, set every 50 to 350 ms, some ending in the past when they are set.
          await limiter.throttle({ key: 'caller', until: new Date(next + ((next * 7) % 120) - 60).toISOString() });
          nextHold = next + 50 + ((next * 13) % 300);
          continue;
        }
        const caller = callers.indexOf(next);
        const grant = await limiter.acquire(ask(rate));
        if (grant.granted) grants.push(next);
        else callers[caller] = retryAt(grant);
      }
      const fullest = Math.max(...grants.map((from) => grants.filter((t) => t >= from && t < from + rate.perMs).length));
      expect(fullest).toBeLessThanOrEqual(9);
      expect(grants.length).toBeLessThanOrEqual(bucket + refill * 20);
    }
  });

  it('a hold on a key with only a concurrency part changes nothing at its end (pins that only; passes without the cap)', async () => {
    const { limiter, at } = onClock();
    const request = ask({ concurrent: 2 });
    await limiter.throttle({ key: 'caller', until: new Date(1_000).toISOString() });
    expect(retryAt(await limiter.acquire(request))).toBe(1_000);
    at(1_000);
    expect(await limiter.acquire(request)).toMatchObject({ granted: true });
    expect(await limiter.acquire(request)).toMatchObject({ granted: true });
    expect(await limiter.acquire(request)).toMatchObject({ granted: false });
  });

  it('a clock gone backwards refills nothing, and the refusal counts from the latest instant seen', async () => {
    const { limiter, at } = onClock();
    const rate = { calls: 20, perMs: 6_000 };
    at(10_000);
    for (let i = 0; i < 4; i++) expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: true });
    at(5_000);
    // A quarter of a token short of one: 0.25 / (14.25 / 6,000) = 105.3 ms after 10,000.
    expect(retryAt(await limiter.acquire(ask(rate)))).toBe(10_106);
    at(10_106);
    expect(await limiter.acquire(ask(rate))).toMatchObject({ granted: true });
  });

  it("a refusal's retryAt gains up to a tenth of its wait, drawn from the limiter's own random source", async () => {
    // 20 a minute: after four, the fifth is 0.25 of a token short, 1,052.6 ms.
    const fifth = async (random: () => number) => {
      const { limiter } = onClock(random);
      for (let i = 0; i < 4; i++) await limiter.acquire(ask({ calls: 20, perMs: 60_000 }));
      return retryAt(await limiter.acquire(ask({ calls: 20, perMs: 60_000 })));
    };
    expect(await fifth(() => 0)).toBe(1_053);
    expect(await fifth(() => 0.5)).toBe(1_106);
    expect(await fifth(() => 0.999)).toBe(1_158);
  });

  it('wakes a waiter as soon as a permit is released', () =>
    inVirtualTime(async () => {
      const limiter = new MemoryLimiter();
      const request = limitRequest({ module: '@acme/crm', team: 't' }, [{ scope: 'module', concurrent: 1 }]);
      const first = await acquireOrWait(limiter, request);
      const started = Date.now();
      setTimeout(() => void first.release(), 30);
      await acquireOrWait(limiter, request);
      // A refusal of a place names a second on: a waiter that slept it out did not wake on the release.
      expect(Date.now() - started).toBeLessThan(500);
    }));

  it('counts a credential limit per credential, and a module limit across them', () => {
    const alice = { module: '@acme/crm', install: 'crm', credential: 'alice', team: 't' };
    const bob = { ...alice, credential: 'bob' };
    const perCredential = [{ scope: 'credential' as const, calls: 1, per: '1m' }];
    expect(limitRequest(alice, perCredential).limits[0]?.key).not.toBe(limitRequest(bob, perCredential).limits[0]?.key);
    const perModule = [{ scope: 'module' as const, concurrent: 1 }];
    expect(limitRequest(alice, perModule).limits[0]?.key).toBe(limitRequest(bob, perModule).limits[0]?.key);
    expect(limitRequest(alice, perCredential).limits[0]).toMatchObject({ calls: 1, perMs: 60_000 });
    expect(limitRequest(alice, [{ scope: 'credential', calls: 900, per: '1m', burst: 200 }]).limits[0]).toMatchObject({ calls: 900, perMs: 60_000, burst: 200 });
  });

  it('passes the ten window case in twenty runs with its own random delay on', async () => {
    const run = contractCase(TEN_WINDOWS);
    for (let i = 0; i < 20; i++) await inVirtualTime(() => run(new MemoryLimiter()));
  });

  it('passes the ten window case for a limiter whose answers come late', async () => {
    const run = contractCase(TEN_WINDOWS);
    for (let i = 0; i < 20; i++) await inVirtualTime(() => run(new FarLimiter()));
  });

  it('fails the ten window case for a limiter that grants one too many in a window', async () => {
    const run = contractCase(TEN_WINDOWS);
    await expect(inVirtualTime(() => run(new QuickLimiter({ random: () => 0 })))).rejects.toThrow(/10 grants within \d+ms, where a window of 2000ms holds at most 9/);
  });

  it('fails the ten window case for a limiter that grants its bucket and then refuses for ever', async () => {
    const run = contractCase(TEN_WINDOWS);
    await expect(inVirtualTime(() => run(new StalledLimiter({ random: () => 0 })))).rejects.toThrow(/more than two short of the bucket plus the refill to the case's end/);
  });

  it('fails the ten window case for a limiter whose refusals name an instant a year on, so its callers stop asking', async () => {
    const run = contractCase(TEN_WINDOWS);
    await expect(inVirtualTime(() => run(new YearLimiter({ random: () => 0 })))).rejects.toThrow(/short of the bucket plus the refill/);
  });

  it('fails the ten window case for a limiter at half the rate', async () => {
    const run = contractCase(TEN_WINDOWS);
    await expect(inVirtualTime(() => run(new HalfRateLimiter({ random: () => 0 })))).rejects.toThrow(/more than two short of the bucket plus the refill to the case's end/);
  });

  it('fails the case of a rate and a concurrency part for a limiter whose refusal names an hour on', async () => {
    const run = contractCase('a limit with a rate and a concurrency part holds a call to both, and a refusal for one spends nothing of the other');
    await expect(run(new HourLimiter({ random: () => 0 }))).rejects.toThrow(/refused for the rate, not the place: retryAt is \d+ms after the request/);
  });

  const IDLE_HOLD = 'a bucket that refilled before a short hold grants one call at the hold\'s end';
  const SHARED_HOLD = 'a shared bucket is capped when the held caller asks, whatever another caller did since the hold ended';

  it('passes the idle hold case and the shared bucket case in five runs each with its own random delay on', async () => {
    for (const name of [IDLE_HOLD, SHARED_HOLD]) {
      const run = contractCase(name);
      for (let i = 0; i < 5; i++) await inVirtualTime(() => run(new MemoryLimiter()));
    }
  });

  it('passes the idle hold case and the shared bucket case for a limiter whose answers come late', async () => {
    for (const name of [IDLE_HOLD, SHARED_HOLD]) await inVirtualTime(() => contractCase(name)(new FarLimiter()));
  });

  it('fails the idle hold case for a limiter that takes the bucket after a hold as it stood at its last grant', async () => {
    await expect(inVirtualTime(() => contractCase(IDLE_HOLD)(new AnchoredLimiter()))).rejects.toThrow(/expected a grant/);
  });

  it('fails the shared bucket case for a limiter that takes the bucket after a hold as it stood at its last grant', async () => {
    await expect(inVirtualTime(() => contractCase(SHARED_HOLD)(new AnchoredLimiter()))).rejects.toThrow(/grants in the 0.5 s after the hold's end/);
  });

  it('fails the shared bucket case for a limiter that does not cap after a hold', async () => {
    await expect(inVirtualTime(() => contractCase(SHARED_HOLD)(new UncappedLimiter({ random: () => 0 })))).rejects.toThrow(/grants in the 0.5 s after the hold's end/);
  });

  it('refuses every request the shared table refuses, as bad_request, with its text', async () => {
    const limiter = new MemoryLimiter();
    const words = (request: RefusedRequest) => sentAsIs(limiter, request).then(() => 'granted', (error: unknown) => `${Reflect.get(Object(error), 'code')}: ${Reflect.get(Object(error), 'message')}`);
    expect(limiterRefusedRequests.length).toBeGreaterThanOrEqual(26);
    for (const { what, request, refusal } of limiterRefusedRequests) expect([what, await words(request)]).toEqual([what, `bad_request: limiter.acquire: ${refusal}`]);
  });

  it('reads a null as an absent field', async () => {
    const limiter = new MemoryLimiter();
    const words = (limits: LimitRequest['limits']) => limiter.acquire({ key: 'k', cost: 1, limits, holdMs: 1_000 }).then(() => 'granted', (error: unknown) => `${Reflect.get(Object(error), 'code')}: ${Reflect.get(Object(error), 'message')}`);
    const rate = { key: 'b', calls: 20, perMs: 60_000 };
    expect(await words([{ ...rate, burst: null }])).toBe('granted');
    expect(await words([{ key: 'b', concurrent: null, calls: null, perMs: null }])).toBe('granted');
  });
});
