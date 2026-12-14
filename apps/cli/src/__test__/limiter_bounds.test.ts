// The checks limiter_module_postgres.test.ts holds the Postgres limiter to, shown to fail on the
// bound each one keeps, and to pass a series that keeps it.

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { mostInWindow, replayBreach, throttleBreach, totalBreach, windowBreach, type Seen } from './limiter_bounds';

/** Grants answered at once, at each of `instants`. */
const at = (...instants: number[]): Seen[] => instants.map((instant) => ({ before: instant, after: instant }));

test('a window check fails on one grant past the most a window holds, and only then', () => {
  const nine = at(...Array.from({ length: 9 }, (_, i) => i * 10));
  assert.equal(windowBreach(nine, { perMs: 2000, most: 9 }), undefined);
  assert.equal(windowBreach([...nine, ...at(1999)], { perMs: 2000, most: 9 }), '10 grants within 1999ms, where a window of 2000ms holds at most 9');
  assert.equal(mostInWindow([...nine, ...at(1999)], 2000), 10);
  assert.equal(mostInWindow([...nine, ...at(2000)], 2000), 9);
  assert.equal(windowBreach([...nine, ...at(2000)], { perMs: 2000, most: 9 }), undefined, 'the tenth a whole window after the first');
  assert.equal(windowBreach([...nine, { before: 1990, after: 2010 }], { perMs: 2000, most: 9 }), undefined, 'a grant that may have come after the window');
});

test('a total check fails on a total more than one short of the bucket plus the refill, or more than one over', () => {
  // "10 per 2 s": a bucket of 2.375 and 7.125 refilled a window; 20 s give 2.375 + 71.25.
  const sizes = { bucket: 2.375, refill: 7.125, perMs: 2000 };
  const evenly = (count: number) => at(...Array.from({ length: count }, (_, i) => (i * 20_000) / (count - 1)));
  assert.equal(totalBreach(evenly(73), sizes), undefined);
  assert.equal(totalBreach(evenly(72), sizes), '72 grants, more than one short of the bucket plus the refill (73.63)');
  assert.equal(totalBreach(evenly(75), sizes), '75 grants, more than one over the bucket plus the refill (73.63)');
});

test('a replay fails when the tokens spent differ from the grants', () => {
  const before = { tokens: 1.375, at: 1_000 };
  const after = { tokens: 0.375, at: 11_000 };
  assert.equal(replayBreach({ before, after, ratePerMs: 0.001, grants: 11 }), undefined);
  assert.equal(replayBreach({ before, after, ratePerMs: 0.001, grants: 12 }), 'the row spent 11 tokens over 12 grants');
  assert.equal(replayBreach({ before, after, ratePerMs: 0.001, grants: 10 }), 'the row spent 11 tokens over 10 grants');
});

test('a throttle check fails on a grant, and on a refusal that names an instant before the throttle ends', () => {
  const until = Date.parse('2030-01-01T00:01:00.000Z');
  const seen: { granted: false; retryAt: string } = { granted: false, retryAt: '2030-01-01T00:01:00.004Z' };
  assert.equal(throttleBreach([seen, seen], until), undefined);
  assert.equal(throttleBreach([seen, { granted: true }], until), '1 of 2 queued acquires granted after the throttle');
  assert.equal(throttleBreach([seen, { granted: false, retryAt: '2030-01-01T00:00:00.501Z' }], until), "1 of 2 queued acquires refused before the throttle's end");
});
