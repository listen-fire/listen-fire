// The bounds the Postgres limiter's trial held its statements to (plans' DESIGN-token-bucket-3,
// section 3), as checks of what callers saw through listen-fire. A caller sees a grant between
// sending its request and reading the answer, so each check is judged the way that cannot fail a
// limiter that kept the bound: a window is never taken as shorter than it was, a total never as
// shorter than it was. Each answers what broke the bound, or undefined.

/** A grant, with the instants either side of the request (epoch ms, the caller's clock). */
export interface Seen {
  before: number;
  after: number;
}

/** `most + 1` grants that must have fallen within one window of `perMs`. */
export function windowBreach(grants: readonly Seen[], options: { perMs: number; most: number }): string | undefined {
  const { perMs, most } = options;
  const sorted = [...grants].sort((a, b) => a.before - b.before);
  for (let i = 0; i + most < sorted.length; i++) {
    const first = sorted[i];
    const past = sorted[i + most];
    if (first === undefined || past === undefined) continue;
    const span = past.after - first.before;
    if (span < perMs) return `${most + 1} grants within ${span}ms, where a window of ${perMs}ms holds at most ${most}`;
  }
  return undefined;
}

/** The most grants that may have fallen within one window of `perMs`, judged as `windowBreach`
 *  judges: the number a report gives against the bound. */
export function mostInWindow(grants: readonly Seen[], perMs: number): number {
  const sorted = [...grants].sort((a, b) => a.before - b.before);
  let most = 0;
  for (let i = 0, j = 0; i < sorted.length; i++) {
    j = Math.max(j, i);
    while (j + 1 < sorted.length && sorted[j + 1]!.after - sorted[i]!.before < perMs) j++;
    most = Math.max(most, j - i + 1);
  }
  return most;
}

/** The grants counted against the bucket plus its refill from the first answer to the last
 *  request: more than one short, or more than one over, breaks it. */
export function totalBreach(grants: readonly Seen[], options: { bucket: number; refill: number; perMs: number }): string | undefined {
  const { bucket, refill, perMs } = options;
  const sorted = [...grants].sort((a, b) => a.before - b.before);
  const first = sorted[0];
  const last = sorted.at(-1);
  if (first === undefined || last === undefined) return 'no grant';
  const least = bucket + (refill * Math.max(0, last.before - first.after)) / perMs;
  const most = bucket + (refill * (last.after - first.before)) / perMs;
  if (sorted.length < least - 1) return `${sorted.length} grants, more than one short of the bucket plus the refill (${least.toFixed(2)})`;
  if (sorted.length > most + 1) return `${sorted.length} grants, more than one over the bucket plus the refill (${most.toFixed(2)})`;
  return undefined;
}

/** A limit's row before and after: the tokens it holds and the database instant they were
 *  reckoned at. */
export interface Row {
  tokens: number;
  at: number;
}

/** A bucket no grant topped up past its size: every grant took a token the row held, and no
 *  refusal wrote, so the tokens spent equal the refill between the two instants less what is
 *  left. */
export function replayBreach(options: { before: Row; after: Row; ratePerMs: number; grants: number }): string | undefined {
  const { before, after, ratePerMs, grants } = options;
  const spent = before.tokens + ratePerMs * (after.at - before.at) - after.tokens;
  if (Math.abs(spent - grants) > 1e-6) return `the row spent ${spent} tokens over ${grants} grants`;
  return undefined;
}

/** Acquires that queued behind a row while a throttle was committed: any grant breaks it, and so
 *  does a refusal naming an instant before the throttle's end (it did not see the throttle). */
export function throttleBreach(answers: readonly ({ granted: true } | { granted: false; retryAt: string })[], until: number): string | undefined {
  const granted = answers.filter((answer) => answer.granted).length;
  if (granted > 0) return `${granted} of ${answers.length} queued acquires granted after the throttle`;
  const early = answers.filter((answer) => !answer.granted && Date.parse(answer.retryAt) < until).length;
  if (early > 0) return `${early} of ${answers.length} queued acquires refused before the throttle's end`;
  return undefined;
}
