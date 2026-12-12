// What the dicer component drew, judged the same way whichever host ran it:
// the kit's Node loader (module-kit's component test) or listen-fire's own
// (apps/cli's). Each check throws with what it found; what was measured is
// answered for the test to print.

import assert from 'node:assert/strict';

const VERSION_4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

export const MEGABYTE = 1_048_576;
const CHUNK = 65_536;

/** One draw of `once`: 32 bytes as hex, an id and a Math.random. */
export interface Draw {
  bytes: string;
  id: string;
  math: number;
}

function draws(text: string): Draw[] {
  const parsed: unknown = JSON.parse(text);
  assert.ok(Array.isArray(parsed) && parsed.length === 2, `\`once\` answers two draws: ${text}`);
  return parsed.map((each: unknown) => {
    const bytes: unknown = Reflect.get(Object(each), 'bytes');
    const id: unknown = Reflect.get(Object(each), 'id');
    const math: unknown = Reflect.get(Object(each), 'math');
    assert.ok(typeof bytes === 'string' && /^[0-9a-f]{64}$/.test(bytes), `32 bytes as hex: ${text}`);
    assert.ok(typeof id === 'string' && VERSION_4.test(id), `a version 4 id: ${text}`);
    assert.ok(typeof math === 'number' && math >= 0 && math < 1, `a number in [0, 1): ${text}`);
    return { bytes, id, math };
  });
}

/** `once` answered by two separate runs (or instances), two draws each: every value differs from every other. */
export function judgeOnce(first: string, second: string): Draw[] {
  const all = [...draws(first), ...draws(second)];
  for (const key of ['bytes', 'id', 'math'] as const) {
    assert.equal(new Set(all.map((draw) => draw[key])).size, all.length, `every ${key} differs, within a run and between runs: ${JSON.stringify(all)}`);
  }
  return all;
}

/** `ids`: 10,000 ids, all different and all version 4. */
export function judgeIds(text: string): { ids: number; distinct: number } {
  const ids: unknown = JSON.parse(text);
  assert.ok(Array.isArray(ids) && ids.length === 10_000, 'ten thousand ids');
  assert.ok(
    ids.every((id) => typeof id === 'string' && VERSION_4.test(id)),
    'every id is version 4 shaped',
  );
  const distinct = new Set(ids).size;
  assert.equal(distinct, ids.length, 'every id differs');
  return { ids: ids.length, distinct };
}

/** What 1 MB of drawn bytes looks like: how often each byte value came, against the 4,096 an even spread gives. */
export interface Spread {
  bytes: number;
  distinctValues: number;
  fewest: number;
  most: number;
  /** Pearson's chi-squared over the 256 values: about 255 for an even spread
   *  (255 degrees of freedom); above 400 happens by chance about once in a
   *  hundred million. */
  chiSquared: number;
  distinctChunks: number;
}

/** `bytes`: 1 MB in base64, drawn 65,536 bytes at a time. A sanity check, not a test of randomness. */
export function judgeBytes(base64: string): Spread {
  const bytes = Buffer.from(JSON.parse(base64), 'base64');
  assert.equal(bytes.length, MEGABYTE, '1 MB');
  const counts = new Array<number>(256).fill(0);
  for (const byte of bytes) counts[byte] += 1;
  const expected = bytes.length / 256;
  const chunks = new Set<string>();
  for (let at = 0; at < bytes.length; at += CHUNK) chunks.add(bytes.subarray(at, at + CHUNK).toString('hex'));
  const spread: Spread = {
    bytes: bytes.length,
    distinctValues: counts.filter((count) => count > 0).length,
    fewest: Math.min(...counts),
    most: Math.max(...counts),
    chiSquared: counts.reduce((sum, count) => sum + (count - expected) ** 2 / expected, 0),
    distinctChunks: chunks.size,
  };
  assert.equal(spread.distinctValues, 256, `every byte value occurs: ${JSON.stringify(spread)}`);
  assert.equal(spread.distinctChunks, MEGABYTE / CHUNK, `no 65,536 byte chunk repeats another: ${JSON.stringify(spread)}`);
  assert.ok(spread.chiSquared < 400, `the byte values are roughly even: ${JSON.stringify(spread)}`);
  return spread;
}
