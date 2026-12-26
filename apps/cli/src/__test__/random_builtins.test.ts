// The random built ins (Number.random, List.shuffle, List.sample), through
// the real tool: a project over a fake CRM whose `Deals` have a `Name` and an
// `Amount` (deals_module), `listen-fire check`, `listen-fire run`, and the
// run's answer read back with `listen-fire runs show`. The host owns each
// run's seed: a fresh one per run, stored with it, or the one `--seed` gives.
// What a run draws is fixed by its seed and how many it has drawn, so a run
// that waits between two draws answers as one that never waited. The record
// shows the seed and each draw. A spelling of another language is answered
// with the built in it means.

import './no_module_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

const HEADER = `crm = connect #crm

`;

/** The generator every host and engine path shares: SplitMix64, its n-th
 *  output read as a fraction of 53 bits, times the most, rounded down. */
function draws(seed: number): (max: number) => number {
  const mask = (1n << 64n) - 1n;
  let state = BigInt(seed);
  return (max) => {
    state = (state + 0x9e3779b97f4a7c15n) & mask;
    let z = state;
    z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & mask;
    z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & mask;
    z = z ^ (z >> 31n);
    const fraction = Number(z >> 11n) / 2 ** 53;
    return Math.min(Math.floor(fraction * max), max - 1);
  };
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
  }
}

listen to manual-[:Invocations]-> fire draws
`;

const NAMES = ['Osprey', 'Kestrel', 'Vireo'];

function expected(seed: number): Record<string, unknown> {
  const draw = draws(seed);
  return {
    random: draw(1000000),
    one: draw(1),
    zero: null,
    negative: null,
    fraction: null,
    pastLargest: null,
    largest: draw(9007199254740991),
    shuffle: shuffled(NAMES, draw),
    shuffleEmpty: [],
    sample: sampled(NAMES, 2, draw),
    samplePastTheCount: NAMES,
    sampleNone: [],
    sampleNegative: [],
    after: draw(1000000),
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
    assert.deepEqual(run.returned.value, expected(seed));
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
  const roll = draws(42)(6);
  const random = run.trace.filter((entry) => entry.kind === 'random').map(({ kind: _, address: _a, place: _p, ...entry }) => entry);
  // A shuffle's answer is recorded as the place each member came from.
  const expectedEntries: Record<string, unknown>[] = [{ call: 'Number.random', seed: 42, from: 0, draws: 1, answer: roll }];
  if (roll !== 0) expectedEntries.push({ call: 'List.shuffle', seed: 42, from: 1, draws: 2, answer: shuffled([0, 1, 2], replay(42, 1)) });
  assert.deepEqual(random, expectedEntries, JSON.stringify(run.trace));
  const text = lf(dir, 'runs', 'show', id);
  assert.equal(text.code, 0, text.out);
  assert.match(text.out, /seed 42/);
  assert.match(text.out, new RegExp(`random: call Number\\.random, seed 42, from 0, draws 1, answer ${roll}`));
});

/** A draw function that has already made `made` draws of the seed. */
function replay(seed: number, made: number): (max: number) => number {
  const draw = draws(seed);
  for (let i = 0; i < made; i++) draw(1);
  return draw;
}

const WAITS = (wait: string) => `${HEADER}function draws(run: <manual-[:Invocations]->>) {
  first = Number.random(1000000)
  order = List.shuffle([1, 2, 3, 4, 5])
${wait}
  second = Number.random(1000000)
  picked = List.sample([1, 2, 3, 4, 5], 2)
  return { first: first, order: order, second: second, picked: picked }
}

listen to manual-[:Invocations]-> fire draws
`;

test('a run that waits between two draws, resumed by another process, draws as one with the same seed that never waited', () => {
  const straight = dealsProject(WAITS(''));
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
    const draw = draws(run.seed as number);
    assert.equal((run.returned.value as { first: number }).first, draw(1000000));
    return run.seed;
  });
  assert.notEqual(seeds[0], seeds[1]);
  const refused = lf(dir, 'run', 'draws', '--seed', '1.5');
  assert.equal(refused.code, 2, refused.out);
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
  g = random.choice(xs)
  h = int.random(10)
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
  said(8, '`List` has no member `random` — pick members at random with `List.sample(list, count)`');
  said(9, "Unknown function 'shuffle' — did you mean `List.shuffle`?");
  said(10, '`Number` has no member `randomInt` — draw a whole number at random with `Number.random(max)`');
  said(11, 'pick members at random with `List.sample(list, count)`');
  said(12, 'did you mean `Number.random`?');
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
