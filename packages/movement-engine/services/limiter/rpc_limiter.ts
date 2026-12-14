// A limiter a limiter module serves: the limiter slot's methods
// (docs/contracts/limiter-slot.md) carried as adapter protocol 2 calls over
// HTTP (a Unix socket on this box). How the contract suite (contract.ts)
// holds listen-fire's limiter (`listen-fire --contract-limiter`), and a limiter module listen-fire
// drives, to the meaning every limiter has.

import { z } from 'zod';
import { SlotClient, startModule, type SlotAddress } from 'module-runtime/module_wire/wire';
import type { LimitGrant, Limiter, LimitRequest } from './limiter';

// ── Lengths of time on the wire ──────────────────────────────────────────────
//
// A limiter module may keep another clock than its host's (`limiter=@lf/postgres`
// reads the database's), and an instant read by the other side's clock moves a
// hold or a wait by the gap between the two (LIMITER-ATTACK.md finding 2). So
// only lengths of time cross the wire, and each side turns one into an instant
// by its own clock here and nowhere else: the host in `holdForMs` and
// `grantOf`, the side that serves a limiter in `heldUntil` and `wireGrant`. A
// `Limiter` in one process keeps instants: one clock.

const MOST_WIRE_MS = Number.MAX_SAFE_INTEGER;
const OLD_LIMITER =
  "a refusal with no retryAfterMs: the limiter speaks the limiter slot's wire of before 0.18.0 (retryAt, an instant) and must be rebuilt for 0.18.0";
const OLD_HOST = "forMs: missing: the host speaks the limiter slot's wire of before 0.18.0 (until, an instant) and must be upgraded to 0.18.0";

function wireMs(value: unknown, least: number): number | undefined {
  return typeof value === 'number' && Number.isInteger(value) && value >= least && value <= MOST_WIRE_MS ? value : undefined;
}

/** The host's side: a hold ending at `until`, as the throttle's `forMs`;
 *  undefined once it has ended, when nothing is left to hold. An `until`
 *  that is not an instant is refused, never read as a hold already over. */
export function holdForMs(until: string, now: number = Date.now()): number | undefined {
  const ends = Date.parse(until);
  if (Number.isNaN(ends)) throw new Error(`a throttle's until is not an instant: ${JSON.stringify(until)}`);
  const left = Math.ceil(ends - now);
  if (!(left >= 1)) return undefined;
  if (left > MOST_WIRE_MS) throw new Error(`a hold of ${left} ms is past what the wire carries (${MOST_WIRE_MS} ms)`);
  return left;
}

/** The host's side: an answer to `limiter.acquire`, a refusal's
 *  `retryAfterMs` read as the instant it ends. A refusal without one is the
 *  wire of before 0.18.0, never a wait of none. */
export function grantOf(answer: unknown, now: number = Date.now()): LimitGrant {
  const read = z.object({ granted: z.boolean(), permit: z.string().optional() }).passthrough().safeParse(answer);
  if (!read.success) throw new Error(`answered ${JSON.stringify(answer)}, not a grant`);
  if (read.data.granted) {
    if (read.data.permit === undefined) throw new Error(`answered ${JSON.stringify(answer)}, a grant with no permit`);
    return { granted: true, permit: read.data.permit };
  }
  if (!('retryAfterMs' in read.data)) throw new Error(OLD_LIMITER);
  const wait = read.data.retryAfterMs;
  const ms = wireMs(wait, 0);
  if (ms === undefined) throw new Error(`retryAfterMs: expected a whole number from 0 to ${MOST_WIRE_MS}, got ${JSON.stringify(wait)}`);
  return { granted: false, retryAt: new Date(now + ms).toISOString() };
}

/** The serving side: a throttle's `forMs`, as the instant the hold ends. A
 *  throttle without one is the wire of before 0.18.0, never a hold of none. */
export function heldUntil(params: Record<string, unknown>, now: number = Date.now()): { key: string; until: string } {
  if (typeof params.key !== 'string') throw new Error('key: expected a string');
  if (!('forMs' in params)) throw new Error(OLD_HOST);
  const ms = wireMs(params.forMs, 1);
  if (ms === undefined) throw new Error(`forMs: expected a whole number from 1 to ${MOST_WIRE_MS}, got ${JSON.stringify(params.forMs)}`);
  return { key: params.key, until: new Date(now + ms).toISOString() };
}

/** The serving side: a grant as the wire says it, a refusal as how long until
 *  it may be granted, rounded up so it is never early. */
export function wireGrant(grant: LimitGrant, now: number = Date.now()): { granted: true; permit: string } | { granted: false; retryAfterMs: number } {
  if (grant.granted) return grant;
  return { granted: false, retryAfterMs: Math.max(0, Math.ceil(Date.parse(grant.retryAt) - now)) };
}

const Nothing = z.null();

export class RpcLimiter implements Limiter {
  private readonly started: Promise<{ client: SlotClient; close(): Promise<void> }>;

  /** The limiter module `command` starts, or the one already at `address`. */
  constructor(command: string, args: readonly string[]);
  constructor(address: SlotAddress);
  constructor(target: string | SlotAddress, args: readonly string[] = []) {
    this.started =
      typeof target === 'string'
        ? startModule(target, args).then((module) => ({ client: new SlotClient(module.address), close: () => module.close() }))
        : Promise.resolve({ client: new SlotClient(target), close: async () => undefined });
    this.started.catch(() => undefined);
  }

  private async call<S extends z.ZodType>(method: string, params: object, schema: S): Promise<z.infer<S>> {
    return (await this.started).client.read(method, params, schema);
  }

  async open(settings: Record<string, string> = {}): Promise<void> {
    await this.call('limiter.open', { settings }, Nothing);
  }

  async acquire(request: LimitRequest): Promise<LimitGrant> {
    return grantOf(await this.call('limiter.acquire', request, z.unknown()));
  }

  async release(permit: string): Promise<void> {
    await this.call('limiter.release', { permit }, Nothing);
  }

  async throttle({ key, until }: { key: string; until: string }): Promise<void> {
    const forMs = holdForMs(until);
    if (forMs !== undefined) await this.call('limiter.throttle', { key, forMs }, Nothing);
  }

  async close(): Promise<void> {
    await (await this.started.catch(() => undefined))?.close();
  }
}
