// The limiter slot's wire carries lengths of time, not instants
// (LIMITER-ATTACK.md finding 2): a host and a limiter module keep two clocks,
// so each side turns a length into an instant by its own.

import { grantOf, heldUntil, holdForMs, wireGrant } from '../rpc_limiter';

const HOUR = 3_600_000;
const LIMITER_NOW = Date.parse('2026-10-21T12:00:00Z');

describe('the limiter wire, across two clocks', () => {
  it('a 30 s hold holds 30 s and a refusal 94 ms from a token waits 94 ms, whatever the host clock', () => {
    for (const skew of [-HOUR, 0, HOUR]) {
      const hostNow = LIMITER_NOW + skew;
      const forMs = holdForMs(new Date(hostNow + 30_000).toISOString(), hostNow);
      expect(forMs).toBe(30_000);
      expect(heldUntil({ key: 'k', forMs }, LIMITER_NOW)).toEqual({ key: 'k', until: new Date(LIMITER_NOW + 30_000).toISOString() });
      const refusal = wireGrant({ granted: false, retryAt: new Date(LIMITER_NOW + 94).toISOString() }, LIMITER_NOW);
      expect(refusal).toEqual({ granted: false, retryAfterMs: 94 });
      expect(grantOf(refusal, hostNow)).toEqual({ granted: false, retryAt: new Date(hostNow + 94).toISOString() });
    }
  });

  it('a hold already ended is not sent', () => {
    expect(holdForMs(new Date(LIMITER_NOW - 1).toISOString(), LIMITER_NOW)).toBeUndefined();
    expect(holdForMs(new Date(LIMITER_NOW).toISOString(), LIMITER_NOW)).toBeUndefined();
  });

  it('a hold whose end is not an instant is refused by name, never read as a hold already over', () => {
    for (const until of ['', 'soon', '2026-13-45T99:00:00Z']) {
      expect(() => holdForMs(until, LIMITER_NOW)).toThrow(`a throttle's until is not an instant: ${JSON.stringify(until)}`);
    }
  });

  it('a limiter of the wire before 0.18.0 is refused by name, its refusal never read as no wait', () => {
    expect(() => grantOf({ granted: false, retryAt: '2026-10-21T12:00:00.094Z' }, LIMITER_NOW)).toThrow(
      "a refusal with no retryAfterMs: the limiter speaks the limiter slot's wire of before 0.18.0 (retryAt, an instant) and must be rebuilt for 0.18.0",
    );
    for (const wait of [-1, 1.5, 1e300, '5', null]) {
      expect(() => grantOf({ granted: false, retryAfterMs: wait }, LIMITER_NOW)).toThrow(`retryAfterMs: expected a whole number from 0 to 9007199254740991, got ${JSON.stringify(wait)}`);
    }
  });

  it('a host of the wire before 0.18.0 is refused by name, its throttle never read as no hold', () => {
    expect(() => heldUntil({ key: 'k', until: '2026-10-21T12:00:30.000Z' }, LIMITER_NOW)).toThrow(
      "forMs: missing: the host speaks the limiter slot's wire of before 0.18.0 (until, an instant) and must be upgraded to 0.18.0",
    );
    for (const hold of [0, -5, 1.5, 1e300, '5', null]) {
      expect(() => heldUntil({ key: 'k', forMs: hold }, LIMITER_NOW)).toThrow(`forMs: expected a whole number from 1 to 9007199254740991, got ${JSON.stringify(hold)}`);
    }
  });
});
