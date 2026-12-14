// The limiter slot's contract suite: one set of cases every limiter is held
// to — the built-in in this process (MemoryLimiter), listen-fire's Rust one over the
// limiter wire (`listen-fire --contract-limiter`), and a limiter module listen-fire drives as
// a process (`listen-fire --contract-limiter-slot`), all in apps/cli's tests. A
// limiter shared by many hosts passes these cases to fill the slot.
//
// Runner-agnostic, as the run host's suite is: each case is a name and an
// async body that throws on failure (node:assert). Every case uses keys of
// its own, so one limiter can serve the whole list.

import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { z } from 'zod';

import { bucketOf, HOLD_MS, RETRY_SPREAD, type LimitBucket, type LimitGrant, type Limiter, type LimitRequest } from './limiter';

// What the table's rows hold, as a wire client may send it: a count that is a float, a burst that is
// a text, a limit's key that is a number, a holdMs that is null or left out. Not a `LimitRequest`,
// which a limiter is entitled to, so each row is sent through `sentAsIs`.
const RefusedLimit = z
  .object({
    key: z.union([z.string(), z.number()]),
    calls: z.number().nullable().optional(),
    perMs: z.number().nullable().optional(),
    concurrent: z.number().nullable().optional(),
    burst: z.union([z.number(), z.string()]).nullable().optional(),
  })
  .strict();

const RefusedRequests = z.object({
  refusedRequests: z.array(
    z.object({
      what: z.string(),
      // Malformed requests, sent as they are to every limiter: an absent or null holdMs, a number
      // for a limit's key, a text for a burst. Each reader holds itself to each row's refusal.
      params: z
        .object({
          key: z.string(),
          cost: z.number(),
          holdMs: z.number().nullable().optional(),
          limits: z.array(RefusedLimit),
        })
        .strict(),
      refusal: z.string(),
    }),
  ),
});

export type RefusedRequest = z.infer<typeof RefusedRequests>['refusedRequests'][number]['params'];

/** `acquire` of a request the table gives, which is not a `LimitRequest` by design: applied rather
 *  than called, so the compiler does not hold the row to the shape the wire may break. */
export function sentAsIs(limiter: Limiter, request: RefusedRequest): Promise<LimitGrant> {
  return Reflect.apply(limiter.acquire, limiter, [request]);
}

/** The requests every limiter refuses as bad_request, with listen-fire's text after
 *  `limiter.acquire: ` (engine-contracts' conformance/limiter-buckets.json, which the Rust
 *  readers hold to as well). Beside engine-contracts' conformance entry, in its source and its build. */
export const limiterRefusedRequests: ReadonlyArray<{ what: string; request: RefusedRequest; refusal: string }> = RefusedRequests.parse(
  JSON.parse(readFileSync(join(dirname(require.resolve('engine-contracts/conformance')), 'limiter-buckets.json'), 'utf8')),
).refusedRequests.map(({ what, params, refusal }) => ({ what, request: params, refusal }));

export interface LimiterContractCase {
  name: string;
  run(limiter: Limiter): Promise<void>;
  /** A case that watches a limit over many windows outlasts a runner's default. */
  timeoutMs?: number;
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, Math.max(0, ms)));

function key(name: string): string {
  return `${name}:${randomUUID()}`;
}

function request(limits: LimitBucket[], extra: Partial<LimitRequest> = {}): LimitRequest {
  return { key: key('caller'), cost: 1, limits, holdMs: HOLD_MS, ...extra };
}

function permitOf(grant: LimitGrant): string {
  assert.ok(grant.granted, `expected a grant, got ${JSON.stringify(grant)}`);
  return grant.permit;
}

/** The refusal's retry instant, in epoch milliseconds. */
function refusedUntil(grant: LimitGrant): number {
  assert.ok(!grant.granted, `expected a refusal, got ${JSON.stringify(grant)}`);
  const at = Date.parse(grant.retryAt);
  assert.ok(Number.isFinite(at), `retryAt ${grant.retryAt} is an instant`);
  return at;
}

/** A grant, with the instants either side of the request: the limiter
 *  counted the call somewhere between them. */
async function granted(limiter: Limiter, at: LimitRequest): Promise<{ before: number; after: number; permit: string }> {
  const before = Date.now();
  const permit = permitOf(await limiter.acquire(at));
  return { before, after: Date.now(), permit };
}

/** A refusal asked at `asked` names an instant no earlier than the earliest
 *  grant, which lies between `earliest.from` and `earliest.to` (the request's
 *  own spread), and no later than that plus the spread the contract allows
 *  (RETRY_SPREAD of the wait), each a millisecond either way for rounding. */
function assertRetryAt({ retryAt, earliest, asked, message }: { retryAt: number; earliest: { from: number; to: number }; asked: number; message: string }): void {
  const latest = earliest.to + RETRY_SPREAD * Math.max(0, earliest.to - asked);
  assert.ok(
    retryAt >= Math.floor(earliest.from) - 1 && retryAt <= Math.ceil(latest) + 1,
    `${message}: retryAt is ${retryAt - asked}ms after the request, expected ${Math.floor(earliest.from) - asked} to ${Math.ceil(latest) - asked}ms`,
  );
}

/** The call is refused as a bad request, by the limiter itself. */
async function refusedAsBadRequest(call: Promise<unknown>, what: string): Promise<void> {
  await assert.rejects(call, (error: unknown) => {
    assert.equal(Reflect.get(Object(error), 'code'), 'bad_request', `${what}: expected the code bad_request, got ${String(error)}`);
    return true;
  });
}

/** How long one token takes to refill under `rate`, in ms. */
function tokenMs(rate: { calls: number; perMs: number; burst?: number }): number {
  return 1 / bucketOf(rate).ratePerMs;
}

export const limiterContractCases: LimiterContractCase[] = [
  {
    name: 'a call under no limit is granted, and releasing a permit twice, or one never given, changes nothing',
    async run(limiter) {
      const permit = permitOf(await limiter.acquire(request([])));
      await limiter.release(permit);
      await limiter.release(permit);
      await limiter.release('not-a-permit');
    },
  },
  {
    name: 'a concurrency limit grants that many at once; a release frees a place',
    async run(limiter) {
      const at = request([{ key: key('concurrent'), concurrent: 2 }]);
      const first = permitOf(await limiter.acquire(at));
      permitOf(await limiter.acquire(at));
      const before = Date.now();
      assert.ok(refusedUntil(await limiter.acquire(at)) > before, 'the refusal names a later instant');
      await limiter.release(first);
      permitOf(await limiter.acquire(at));
    },
  },
  {
    // 20 a minute: a bucket of 4.75 (a quarter of 95% of 20), refilled 14.25 a minute.
    name: 'a rate limit grants its bucket at once, then refuses until one token refills, and says when',
    async run(limiter) {
      const rate = { key: key('rate'), calls: 20, perMs: 60_000 };
      const at = request([rate]);
      const first = await granted(limiter, at);
      for (let i = 0; i < 3; i++) await granted(limiter, at);
      const asked = Date.now();
      const retryAt = refusedUntil(await limiter.acquire(at));
      // A quarter of a token is left, so a whole one is there a quarter of a token's refill after the first grant.
      const quarter = tokenMs(rate) / 4;
      assertRetryAt({ retryAt, earliest: { from: first.before + quarter, to: first.after + quarter }, asked, message: 'refused until one token is back' });
      await sleep(retryAt - Date.now() + 20);
      await granted(limiter, at);
      refusedUntil(await limiter.acquire(at));
    },
  },
  {
    // "10 per 2 s": a bucket of 2.375, refilled 7.125 every 2 s. Three
    // callers ask again at each refusal's retryAt, for ten windows. A window
    // starts at a grant: the most it may hold is the bucket plus the refill,
    // rounded up, less one (9). A grant is placed between the instants either
    // side of its request, so a window is never judged shorter than it was.
    // The ten windows run from the first grant's answer, so the wire's delay
    // before it costs the callers nothing. A caller told to wait asks again
    // at the instant it was told, if that falls within the ten windows. The
    // total is judged against what the bucket could have supplied by the
    // case's end (the bucket and the refill up to then), less two: a token
    // part refilled at the end, and one whole a moment before it that a
    // limiter's own spread moved past the end, are not a fault. A limiter
    // that stops granting is, however late the instant it names
    // (LIMITER-ATTACK.md finding 8): its callers stop asking, and the supply
    // to the end is still counted.
    name: 'no window of a rate limit passes more than its calls, and callers retrying get the bucket plus the refill',
    timeoutMs: 60_000,
    async run(limiter) {
      const rate = { key: key('windows'), calls: 10, perMs: 2_000 };
      const { bucket, refill } = bucketOf(rate);
      const most = Math.ceil(bucket + refill) - 1;
      const windows = 10;
      const first = await granted(limiter, request([rate]));
      const grants: Array<{ before: number; after: number }> = [first];
      const end = first.after + windows * rate.perMs;
      const caller = async (): Promise<void> => {
        const at = request([rate]);
        while (Date.now() < end) {
          const before = Date.now();
          const grant = await limiter.acquire(at);
          if (grant.granted) grants.push({ before, after: Date.now() });
          else await sleep(Math.min(Date.parse(grant.retryAt), end) - Date.now());
        }
      };
      await Promise.all([caller(), caller(), caller()]);
      grants.sort((a, b) => a.before - b.before);
      for (let i = 0; i + most < grants.length; i++) {
        const first = grants[i];
        const past = grants[i + most];
        assert.ok(first !== undefined && past !== undefined);
        assert.ok(past.after - first.before >= rate.perMs, `${most + 1} grants within ${past.after - first.before}ms, where a window of ${rate.perMs}ms holds at most ${most}`);
      }
      const supplied = bucket + (refill * (end - first.after)) / rate.perMs;
      assert.ok(grants.length >= supplied - 2, `${grants.length} grants in ${end - first.after}ms, more than two short of the bucket plus the refill to the case's end (${supplied})`);
    },
  },
  {
    // 20 a minute: a bucket of 4.75.
    name: 'a call costing more counts for more against a rate limit',
    async run(limiter) {
      const rate = { key: key('rate'), calls: 20, perMs: 60_000 };
      permitOf(await limiter.acquire(request([rate], { cost: 3 })));
      refusedUntil(await limiter.acquire(request([rate], { cost: 3 })));
      permitOf(await limiter.acquire(request([rate], { cost: 1 })));
      refusedUntil(await limiter.acquire(request([rate], { cost: 1 })));
    },
  },
  {
    // 20 per 6 s: a bucket of 4.75, one token back every 421 ms.
    name: 'a call costing more than the bucket waits for a full bucket, and empties it',
    async run(limiter) {
      const rate = { key: key('rate'), calls: 20, perMs: 6_000 };
      const first = await granted(limiter, request([rate]));
      const asked = Date.now();
      const retryAt = refusedUntil(await limiter.acquire(request([rate], { cost: 50 })));
      const full = tokenMs(rate);
      assertRetryAt({ retryAt, earliest: { from: first.before + full, to: first.after + full }, asked, message: 'refused until the bucket is full again' });
      await sleep(retryAt - Date.now() + 20);
      permitOf(await limiter.acquire(request([rate], { cost: 50 })));
      refusedUntil(await limiter.acquire(request([rate])));
    },
  },
  {
    name: 'a throttle refuses its key until then, and no other key',
    async run(limiter) {
      const throttled = request([]);
      // Seconds, not milliseconds: over a module's wire the throttle and the
      // acquire are two round trips, which have outlasted a 400 ms window.
      const until = Date.now() + 3_000;
      await limiter.throttle({ key: throttled.key, until: new Date(until).toISOString() });
      assert.ok(refusedUntil(await limiter.acquire(throttled)) >= until - 1, 'refused until the throttle ends');
      permitOf(await limiter.acquire(request([])));
      await sleep(until - Date.now() + 30);
      permitOf(await limiter.acquire(throttled));
    },
  },
  {
    // "20 per 2 s": a bucket of 4.75, a token back every 140.35 ms, 14.25 every 2 s. One call
    // leaves 3.75; a hold follows. From its end the bucket holds at most one token and refills
    // from then, so callers asking as fast as they can get at most 2 within one token's refill
    // (not the 4 a full bucket would pass) and at most 15 within 2 s (1 + 14.25). A grant counts
    // by the instant its answer came, so a window is never judged longer than it was; the
    // limiter's clock may differ from this one by less than a token's refill.
    name: 'after a hold ends, calls resume at the steady rate: at most one token at its end, refilled from then',
    timeoutMs: 20_000,
    async run(limiter) {
      const rate = { key: key('after-hold'), calls: 20, perMs: 2_000 };
      const caller = key('held');
      permitOf(await limiter.acquire(request([rate], { key: caller })));
      // Seconds, as in the throttle case: a module's wire is two round trips.
      const until = Date.now() + 2_000;
      await limiter.throttle({ key: caller, until: new Date(until).toISOString() });
      const end = until + rate.perMs;
      const grants: Array<{ before: number; after: number }> = [];
      const ask = async (): Promise<void> => {
        const at = request([rate], { key: caller });
        while (Date.now() < end) {
          const before = Date.now();
          const grant = await limiter.acquire(at);
          if (grant.granted) grants.push({ before, after: Date.now() });
          else await sleep(Math.min(Date.parse(grant.retryAt), end) - Date.now());
        }
      };
      await Promise.all([ask(), ask(), ask()]);
      const early = grants.filter((grant) => grant.after < until);
      assert.equal(early.length, 0, `${early.length} grants before the hold ended`);
      const { refill } = bucketOf(rate);
      const firstToken = grants.filter((grant) => grant.after < until + tokenMs(rate)).length;
      assert.ok(firstToken <= 2, `${firstToken} grants within ${Math.round(tokenMs(rate))}ms of the hold's end, where one token and one refilled allow 2`);
      const firstWindow = grants.filter((grant) => grant.after < until + rate.perMs).length;
      assert.ok(firstWindow <= Math.floor(1 + refill), `${firstWindow} grants within ${rate.perMs}ms of the hold's end, where one token and the refill allow ${Math.floor(1 + refill)}`);
      assert.ok(firstWindow >= Math.floor(refill) - 2, `${firstWindow} grants within ${rate.perMs}ms of the hold's end: the steady rate did not resume`);
    },
  },
  {
    // "2 per 2 s": a bucket of 1, a token back every 2 s. One call empties it; the caller then
    // idles 2.2 s, so the bucket is whole again, and a hold of 0.4 s follows. A hold's end
    // leaves the bucket what it holds anyway, capped at one token: the one call goes within
    // 100 ms of the hold's end, where a limiter that took the bucket as it stood at the last
    // grant (empty) would make the caller wait the 2 s for a token.
    name: 'a bucket that refilled before a short hold grants one call at the hold\'s end',
    timeoutMs: 20_000,
    async run(limiter) {
      const rate = { key: key('idle-hold'), calls: 2, perMs: 2_000 };
      const caller = key('held');
      permitOf(await limiter.acquire(request([rate], { key: caller })));
      await sleep(2_200);
      const until = Date.now() + 400;
      await limiter.throttle({ key: caller, until: new Date(until).toISOString() });
      await sleep(until + 100 - Date.now());
      permitOf(await limiter.acquire(request([rate], { key: caller })));
    },
  },
  {
    // "100 per 2 s": a bucket of 23.75, 35.6 tokens a second. Callers A and B name one bucket.
    // A is held for 1.5 s, which the bucket refills through. When the hold ends B is granted
    // once, and then A's callers ask as fast as they can for 0.5 s: B's grant does not lift A's
    // cap, so A gets one token and the 0.5 s of refill (18), not the 22 a full bucket holds.
    name: 'a shared bucket is capped when the held caller asks, whatever another caller did since the hold ended',
    timeoutMs: 20_000,
    async run(limiter) {
      const shared = { key: key('shared'), calls: 100, perMs: 2_000 };
      const held = key('held');
      const other = key('other');
      permitOf(await limiter.acquire(request([shared], { key: held })));
      const until = Date.now() + 1_500;
      await limiter.throttle({ key: held, until: new Date(until).toISOString() });
      await sleep(until + 20 - Date.now());
      permitOf(await limiter.acquire(request([shared], { key: other })));
      const windowEnd = until + 500;
      let grants = 0;
      const ask = async (): Promise<void> => {
        const at = request([shared], { key: held });
        while (Date.now() < windowEnd) {
          const grant = await limiter.acquire(at);
          if (grant.granted) {
            if (Date.now() < windowEnd) grants++;
          } else await sleep(Math.min(Date.parse(grant.retryAt), windowEnd) - Date.now());
        }
      };
      await Promise.all([ask(), ask(), ask()]);
      const { ratePerMs } = bucketOf(shared);
      const most = Math.floor(1 + ratePerMs * (500 + 20)) + 1;
      assert.ok(grants <= most, `${grants} grants in the 0.5 s after the hold's end, where one token and the refill allow ${most - 1}`);
      assert.ok(grants >= 1, 'no grant after the hold ended');
    },
  },
  {
    // 10 a minute: a bucket of 2.375, so two calls and no third.
    name: 'a refused call spends nothing in its other limits',
    async run(limiter) {
      const rate = { key: key('rate'), calls: 10, perMs: 60_000 };
      const one = { key: key('concurrent'), concurrent: 1 };
      const first = permitOf(await limiter.acquire(request([rate, one])));
      refusedUntil(await limiter.acquire(request([rate, one])));
      await limiter.release(first);
      // Had the refusal spent its token, this one would be refused too.
      permitOf(await limiter.acquire(request([rate, one])));
      refusedUntil(await limiter.acquire(request([rate])));
    },
  },
  {
    // 10 a minute and one at once, in one limit: a bucket of 2.375.
    name: 'a limit with a rate and a concurrency part holds a call to both, and a refusal for one spends nothing of the other',
    async run(limiter) {
      const both = { key: key('both'), calls: 10, perMs: 60_000, concurrent: 1 };
      const first = await granted(limiter, request([both]));
      refusedUntil(await limiter.acquire(request([both])));
      await limiter.release(first.permit);
      // Had the refusal for the place spent a token, the rate would refuse this one.
      const second = permitOf(await limiter.acquire(request([both])));
      await limiter.release(second);
      // Two tokens of 2.375 spent: the place is free and the rate is not. The
      // bucket had 1.375 after the first grant and refills as it goes, so the
      // 0.625 it lacks is back that long after the first grant (about 5.3 s).
      const asked = Date.now();
      const retryAt = refusedUntil(await limiter.acquire(request([both])));
      const lacking = 0.625 * tokenMs(both);
      assertRetryAt({ retryAt, earliest: { from: first.before + lacking, to: first.after + lacking }, asked, message: 'refused for the rate, not the place' });
    },
  },
  {
    name: 'a declared burst sizes the bucket, and a burst the limit cannot hold is refused as bad_request',
    async run(limiter) {
      // 900 a minute: 95% is 855, so a burst of 854 leaves one call of refill and 855 none.
      await refusedAsBadRequest(limiter.acquire(request([{ key: key('burst'), calls: 900, perMs: 60_000, burst: 855 }])), 'burst 855 of 900');
      permitOf(await limiter.acquire(request([{ key: key('burst'), calls: 900, perMs: 60_000, burst: 854 }])));
      await refusedAsBadRequest(limiter.acquire(request([{ key: key('burst'), calls: 900, perMs: 60_000, burst: 0 }])), 'burst 0');
      await refusedAsBadRequest(limiter.acquire(request([{ key: key('burst'), calls: 900, perMs: 60_000, burst: 1.5 }])), 'burst 1.5');
      await refusedAsBadRequest(limiter.acquire(request([{ key: key('burst'), calls: 2, perMs: 60_000, burst: 1 }])), 'burst on 2 calls');
      await refusedAsBadRequest(limiter.acquire(request([{ key: key('burst'), concurrent: 1, burst: 1 }])), 'burst without calls');
      // 20 a minute with a burst of 18: eighteen at once, not the default 4.
      const at = request([{ key: key('burst'), calls: 20, perMs: 60_000, burst: 18 }]);
      for (let i = 0; i < 18; i++) permitOf(await limiter.acquire(at));
      refusedUntil(await limiter.acquire(at));
    },
  },
  {
    name: 'a burst of null is read as no burst',
    async run(limiter) {
      // 20 a minute: the default bucket of 4.75 gives four at once, as with no burst at all.
      const at = request([{ key: key('burst'), calls: 20, perMs: 60_000, burst: null }]);
      for (let i = 0; i < 4; i++) permitOf(await limiter.acquire(at));
      refusedUntil(await limiter.acquire(at));
    },
  },
  {
    name: 'a number that is not a whole number above 0, within the safe integers, is refused as bad_request, and so is a rate half given, a key named twice, a key that is not a text, a holdMs below 1 and a burst the contract refuses',
    async run(limiter) {
      for (const { what, request: refused } of limiterRefusedRequests) {
        // Keys of this run's own, a key named twice still named twice.
        const own = new Map(refused.limits.map((limit) => [limit.key, typeof limit.key === 'string' ? key(limit.key) : limit.key]));
        const limits = refused.limits.map((limit) => ({ ...limit, key: own.get(limit.key) ?? limit.key }));
        await refusedAsBadRequest(sentAsIs(limiter, { ...refused, key: key(refused.key), limits }), what);
      }
    },
  },
  {
    name: 'limits on different buckets are counted apart',
    async run(limiter) {
      permitOf(await limiter.acquire(request([{ key: key('a'), concurrent: 1 }])));
      permitOf(await limiter.acquire(request([{ key: key('b'), concurrent: 1 }])));
    },
  },
  {
    name: 'a permit never released lapses after its hold',
    async run(limiter) {
      const at = request([{ key: key('concurrent'), concurrent: 1 }], { holdMs: 300 });
      permitOf(await limiter.acquire(at));
      refusedUntil(await limiter.acquire(at));
      await sleep(400);
      permitOf(await limiter.acquire(at));
    },
  },
];
