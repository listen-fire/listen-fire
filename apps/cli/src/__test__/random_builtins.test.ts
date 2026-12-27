// The random built ins (Number.random, List.shuffle, List.sample), through
// the real tool: a project over a fake CRM whose `Deals` have a `Name` and an
// `Amount` (deals_module), `listen-fire check`, `listen-fire run`, and the
// run's answer read back with `listen-fire runs show`. The host owns each
// run's seed: a fresh one per run, stored with it, or the one `--seed` gives.
// What a run draws is fixed by its seed and the place of each draw: the
// address of the statement it is in and its order among that statement's
// draws. So a run that waits between two draws answers as one that never
// waited, and the tool and the embedded host draw the same. The record shows
// the seed and each draw with its place. A spelling of another language is
// answered with the built in it means.

import './no_module_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

const HEADER = `crm = connect #crm

`;

const MASK = (1n << 64n) - 1n;

/** The `n`-th output (from 0) of SplitMix64 started at `seed`. */
function splitmix(seed: bigint, n: bigint): bigint {
  let z = (seed + (n + 1n) * 0x9e3779b97f4a7c15n) & MASK;
  z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & MASK;
  z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & MASK;
  return z ^ (z >> 31n);
}

/** FNV-1a, 64 bits, over the text's UTF-8 bytes. */
function fnv(text: string): bigint {
  let hash = 0xcbf29ce484222325n;
  for (const byte of new TextEncoder().encode(text)) hash = ((hash ^ BigInt(byte)) * 0x100000001b3n) & MASK;
  return hash;
}

/** The numbers one call draws, as every host and engine path draws them:
 *  the seed mixed with the hash of the statement's address gives the
 *  address's stream, the call's order among the statement's draws picks
 *  that stream's output, and that output's own outputs, read as fractions of
 *  53 bits, times the most, rounded down, are the call's numbers in turn. */
function drawsAt(seed: number, address: string, draw: number): (max: number) => number {
  const call = splitmix(BigInt(seed) ^ fnv(address), BigInt(draw));
  let made = 0n;
  return (max) => Math.floor((Number(splitmix(call, made++) >> 11n) / 2 ** 53) * max);
}

/** A whole number from 0 up to `max` drawn by the call at `address`, `draw`. */
function drawn(seed: number, address: string, draw: number, max: number): number {
  return drawsAt(seed, address, draw)(max);
}

function shuffled<T>(xs: T[], draw: (max: number) => number): T[] {
  const out = [...xs];
  for (let i = out.length - 1; i > 0; i--) {
    const j = draw(i + 1);
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

function sampled<T>(xs: T[], count: number, draw: (max: number) => number): T[] {
  if (count <= 0) return [];
  if (count >= xs.length) return [...xs];
  const out = [...xs];
  for (let i = 0; i < count; i++) {
    const j = i + draw(out.length - i);
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out.slice(0, count);
}

const RANDOM = `${HEADER}function draws(run: <manual-[:Invocations]->>) {
  names = crm-[d:Deals ORDER BY d.Amount DESC]-> {
    return d.Name
  }
  return {
    random: Number.random(1000000),
    one: Number.random(1),
    zero: Number.random(0),
    negative: Number.random(-3),
    fraction: Number.random(2.5),
    pastLargest: Number.random(9007199254740992),
    largest: Number.random(9007199254740991),
    shuffle: List.shuffle(names),
    shuffleEmpty: List.shuffle([]),
    sample: List.sample(names, 2),
    samplePastTheCount: List.sample(names, 5),
    sampleNone: List.sample(names, 0),
    sampleNegative: List.sample(names, -1),
    after: Number.random(1000000),
    die: Number.random(6) + 1,
  }
}

listen to manual-[:Invocations]-> fire draws
`;

const NAMES = ['Osprey', 'Kestrel', 'Vireo'];

/** Every call is in the one `return` statement, the function's second (`s1`),
 *  and takes its place in the order the object's members are written. */
function expected(seed: number): Record<string, unknown> {
  const at = (draw: number) => drawsAt(seed, 's1', draw);
  return {
    random: at(0)(1000000),
    one: 0,
    zero: 0,
    negative: at(3)(-3),
    fraction: at(4)(2.5),
    pastLargest: at(5)(9007199254740992),
    largest: at(6)(9007199254740991),
    shuffle: shuffled(NAMES, at(7)),
    shuffleEmpty: [],
    sample: sampled(NAMES, 2, at(9)),
    samplePastTheCount: NAMES,
    sampleNone: [],
    sampleNegative: [],
    after: at(13)(1000000),
    die: at(14)(6) + 1,
  };
}

/** The example project with the fake CRM in place of its movements, and `program` its one file. */
function dealsProject(program: string): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/crm');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'deals_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: crm\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/draws.mvt'), program);
  return dir;
}

function runId(out: string): string {
  const id = /^run (\S+) /m.exec(out)?.[1];
  assert.ok(id !== undefined, out);
  return id;
}

interface Shown {
  run: { status: string; seed: unknown; returned: { value: unknown }; trace: { kind: string; [key: string]: unknown }[] };
}

function shown(dir: string, id: string): Shown['run'] {
  const out = lf(dir, 'runs', 'show', id, '--json');
  assert.equal(out.code, 0, out.out);
  return (JSON.parse(out.out) as Shown).run;
}

test('every random built in checks clean, runs, and answers from the seed it is given, at its edges', () => {
  const dir = dealsProject(RANDOM);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, / 0 error\(s\)/);
  for (const seed of [42, 7]) {
    const ran = lf(dir, 'run', 'draws', '--seed', String(seed));
    assert.equal(ran.code, 0, ran.out);
    const run = shown(dir, runId(ran.out));
    assert.equal(run.status, 'completed', JSON.stringify(run));
    assert.equal(run.seed, seed);
    const value = run.returned.value as Record<string, number>;
    assert.deepEqual(value, expected(seed));
    assert.ok(value.negative >= -3 && value.negative <= 0 && [0, 1, 2].includes(value.fraction), JSON.stringify(value));
  }
});

const PLACES = `${HEADER}function twice() {
  return Number.random(1000000)
}

function draws(run: <manual-[:Invocations]->>) {
  same = [Number.random(1000000), Number.random(1000000)]
  here = twice()
  there = twice()
  each = map([1, 2, 3], (n) => Number.random(1000000))
  return { same: same, here: here, there: there, each: each }
}

listen to manual-[:Invocations]-> fire draws
`;

test('two draws on one line differ, one function draws by where it is called from, and each member draws its own', () => {
  const dir = dealsProject(PLACES);
  const ran = lf(dir, 'run', 'draws', '--seed', '42');
  assert.equal(ran.code, 0, ran.out);
  const run = shown(dir, runId(ran.out));
  assert.equal(run.status, 'completed', JSON.stringify(run));
  const value = run.returned.value as { same: number[]; here: number; there: number; each: number[] };
  assert.deepEqual(value, {
    same: [drawn(42, 's0', 0, 1000000), drawn(42, 's0', 1, 1000000)],
    here: drawn(42, 's1.c0.s0', 0, 1000000),
    there: drawn(42, 's2.c0.s0', 0, 1000000),
    each: [0, 1, 2].map((member) => drawn(42, `s3.c0.i${member}.s0`, 0, 1000000)),
  });
  const all = [...value.same, value.here, value.there, ...value.each];
  assert.equal(new Set(all).size, all.length, `every place draws its own number: ${JSON.stringify(all)}`);
});

/** The same program and seeds as the embedded host's test of a run's draws
 *  (packages/embed/__test__/embedded_host.unit.test.ts): both read these numbers. */
const ROLL = `function roll(run: <manual-[:Invocations]->>) {
  return Number.random(1000000)
}

listen to manual-[:Invocations]-> fire roll
`;
const ROLLED: Record<number, number> = { 42: 236571, 7: 199351 };

test('the same seed draws the same numbers through the tool as through the embedded host', () => {
  const dir = dealsProject(ROLL);
  for (const seed of [42, 7]) {
    assert.equal(drawn(seed, 's0', 0, 1000000), ROLLED[seed]);
    const ran = lf(dir, 'run', 'roll', '--seed', String(seed));
    assert.equal(ran.code, 0, ran.out);
    const run = shown(dir, runId(ran.out));
    assert.equal(run.returned.value, ROLLED[seed], JSON.stringify(run));
  }
});

test('the record shows the seed and each draw, so runs show says why a run took its branch', () => {
  const dir = dealsProject(`${HEADER}function draws(run: <manual-[:Invocations]->>) {
  roll = Number.random(6)
  if (roll == 0) {
    return "zero"
  }
  return List.shuffle(["a", "b", "c"])
}

listen to manual-[:Invocations]-> fire draws
`);
  const ran = lf(dir, 'run', 'draws', '--seed', '42');
  assert.equal(ran.code, 0, ran.out);
  const id = runId(ran.out);
  const run = shown(dir, id);
  const roll = drawn(42, 's0', 0, 6);
  const random = run.trace.filter((entry) => entry.kind === 'random').map(({ kind: _, address: _a, place: _p, ...entry }) => entry);
  // Each entry names its place: `at`, the statement's address as the trace
  // writes one, and `draw`, the call's order among that statement's draws.
  // A shuffle's answer is recorded as the place each member came from.
  const expectedEntries: Record<string, unknown>[] = [{ call: 'Number.random', seed: 42, at: 's0', draw: 0, answer: roll }];
  if (roll !== 0) expectedEntries.push({ call: 'List.shuffle', seed: 42, at: 's2', draw: 0, answer: shuffled([0, 1, 2], drawsAt(42, 's2', 0)) });
  assert.deepEqual(random, expectedEntries, JSON.stringify(run.trace));
  const text = lf(dir, 'runs', 'show', id);
  assert.equal(text.code, 0, text.out);
  assert.match(text.out, /seed 42/);
  assert.match(text.out, new RegExp(`random Number\\.random: ${roll} \\(seed 42; at s0, draw 0\\)`));
});

const WAITS = (wait: string) => `${HEADER}function draws(run: <manual-[:Invocations]->>) {
  before = Number.random(1000000)
  order = List.shuffle([1, 2, 3, 4, 5])
${wait}
  after = Number.random(1000000)
  picked = List.sample([1, 2, 3, 4, 5], 2)
  return { before: before, order: order, after: after, picked: picked }
}

listen to manual-[:Invocations]-> fire draws
`;

test('a run that waits between two draws, resumed by another process, draws as one with the same seed that never waited', () => {
  // A statement in the wait's place, so every draw is at the same address.
  const straight = dealsProject(WAITS('  waited = 0'));
  const ran = lf(straight, 'run', 'draws', '--seed', '1234');
  assert.equal(ran.code, 0, ran.out);
  const never = shown(straight, runId(ran.out));
  assert.equal(never.status, 'completed', JSON.stringify(never));

  const waiting = dealsProject(WAITS('  await sleep(1h)'));
  const parked = lf(waiting, 'run', 'draws', '--seed', '1234');
  assert.equal(parked.code, 0, parked.out);
  assert.match(parked.out, /draws parked/);
  const id = runId(parked.out);
  const resumed = lf(waiting, 'resume', id);
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, /draws completed/);
  const waited = shown(waiting, id);
  assert.equal(waited.status, 'completed', JSON.stringify(waited));
  assert.deepEqual(waited.returned.value, never.returned.value);
  assert.equal(waited.seed, 1234);
});


test('a run given no seed gets a fresh one from the host, kept with the run', () => {
  const dir = dealsProject(WAITS(''));
  const seeds = [0, 1].map(() => {
    const ran = lf(dir, 'run', 'draws');
    assert.equal(ran.code, 0, ran.out);
    const run = shown(dir, runId(ran.out));
    assert.equal(run.status, 'completed', JSON.stringify(run));
    assert.ok(Number.isSafeInteger(run.seed) && (run.seed as number) >= 0, String(run.seed));
    assert.equal((run.returned.value as { before: number }).before, drawn(run.seed as number, 's0', 0, 1000000));
    return run.seed;
  });
  assert.notEqual(seeds[0], seeds[1]);
  const refused = lf(dir, 'run', 'draws', '--seed', '1.5');
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /--seed 1\.5: a whole number from 0 to 9007199254740991/);
});

const WRONG = `${HEADER}function wrong(run: <manual-[:Invocations]->>) {
  xs = [1, 2, 3]
  a = Number.random()
  b = random(10)
  c = randint(1, 6)
  d = List.random(xs)
  e = shuffle(xs)
  f = Number.randomInt(10)
  return a
}

listen to manual-[:Invocations]-> fire wrong
`;

test('another language spelling of a random built in is refused with the built in it means', () => {
  const dir = dealsProject(WRONG);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  const said = (line: number, message: string) => assert.ok(new RegExp(`draws\\.mvt:${line}:`).test(checked.out) && checked.out.includes(message), `${line}: ${message}\n${checked.out}`);
  said(5, 'a fraction is `Number.random(1000000) / 1000000`');
  said(6, "Unknown function 'random' — draw a whole number at random with `Number.random(max)`");
  said(7, "Unknown function 'randint' — draw a whole number at random with `Number.random(max)`");
  said(8, '`List` has no member `random` — pick members of a list at random with `List.sample(list, count)`');
  said(9, "Unknown function 'shuffle' — did you mean `List.shuffle`?");
  said(10, '`Number` has no member `randomInt` — draw a whole number at random with `Number.random(max)`');
});

test('a run that calls Math.random fails naming Number.random', () => {
  const dir = dealsProject(`${HEADER}function wrong(run: <manual-[:Invocations]->>) {
  return Math.random()
}

listen to manual-[:Invocations]-> fire wrong
`);
  const ran = lf(dir, 'run', 'wrong');
  const run = shown(dir, runId(ran.out));
  assert.equal(run.status, 'failed', JSON.stringify(run));
  assert.match(JSON.stringify(run), /Number\.random\(max\)/);
});
