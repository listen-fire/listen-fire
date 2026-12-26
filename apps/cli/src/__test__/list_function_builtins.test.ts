// The list built ins modelled on Gleam's `list` that take a function
// (List.indexMap, List.foldUntil, List.takeWhile and the rest), with
// `reduce` with no start and `Number.range`, each with its edges, through the
// real tool: a project over a fake CRM whose `Deals` have a `Name` and an
// `Amount` (deals_module), `listen-fire check`, `listen-fire run`, and the
// run's answer read back with `listen-fire runs show`. A function handed to
// one is called with exactly the arguments the built in's row names, and one
// that stops at a member calls its function on no member after it.

import './no_module_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

const HEADER = `crm = connect #crm

`;

const LISTS = `${HEADER}function lists(run: <manual-[:Invocations]->>) {
  amounts = crm-[d:Deals ORDER BY d.Amount DESC]-> {
    return d.Amount
  }
  names = crm-[d:Deals ORDER BY d.Amount DESC]-> {
    return d.Name
  }
  none = List.take(amounts, 0)
  return {
    indexMap: List.indexMap(names, (x, i) => "\${i}:\${x}"),
    indexFold: List.indexFold(amounts, (carried, x, i) => carried + x * i, 0),
    map2: List.map2(names, [1, 2], (x, y) => "\${x}\${y}"),
    mapFold: List.mapFold(amounts, (carried, x) => [carried + x, carried], 0),
    mapFoldOfEmpty: List.mapFold(none, (carried, x) => [carried + x, carried], 0),
    reduceRight: List.reduceRight(names, (carried, x) => "\${carried}\${Text.first(x) ?? ""}", ""),
    reduceRightOfEmpty: List.reduceRight(none, (carried, x) => carried + x, 7),
    foldUntil: List.foldUntil(amounts, (carried, x) => {
      return { value: carried + x, done: carried + x >= 8 }
    }, 0),
    foldUntilNeverDone: List.foldUntil(amounts, (carried, x) => {
      return { value: carried + x, done: false }
    }, 0),
    foldUntilOfEmpty: List.foldUntil(none, (carried, x) => {
      return { value: carried + x, done: true }
    }, 4),
    scan: List.scan(amounts, (carried, x) => carried + x, 0),
    scanOfEmpty: List.scan(none, (carried, x) => carried + x, 0),
    takeWhile: List.takeWhile(amounts, (x) => x > 2),
    takeWhileStops: List.takeWhile(amounts, (x) => {
      if (x < 3) {
        fail("takeWhile called its function on \${x}, after the member that failed")
      }
      return x > 3
    }),
    dropWhile: List.dropWhile(amounts, (x) => x > 4),
    dropWhileAll: List.dropWhile(amounts, (x) => x > 0),
    splitWhile: List.splitWhile(amounts, (x) => x > 4),
    chunk: List.chunk([1, 1, 2, 3, 3], (x) => x % 2),
    chunkOfEmpty: List.chunk(none, (x) => x % 2),
    flatMap: List.flatMap(amounts, (x) => [x, x]),
    reduce: reduce(amounts, (carried, x) => carried + x),
    reduceOfEmpty: reduce(none, (carried, x) => carried + x),
    range: Number.range(0, 4, (carried, n) => carried + n, 0),
    rangeDown: Number.range(3, 0, (carried, n) => "\${carried}\${n}", ""),
    rangeEqualEnds: Number.range(2, 2, (carried, n) => carried + n, 9),
    compactOfMap: List.compact(map(amounts, (x) => x > 2 ? x : null)),
  }
}

listen to manual-[:Invocations]-> fire lists
`;

const ANSWERS = {
  indexMap: ['0:Osprey', '1:Kestrel', '2:Vireo'],
  indexFold: 7,
  map2: ['Osprey1', 'Kestrel2'],
  mapFold: [10, [0, 5, 8]],
  mapFoldOfEmpty: [0, []],
  reduceRight: 'VKO',
  reduceRightOfEmpty: 7,
  foldUntil: 8,
  foldUntilNeverDone: 10,
  foldUntilOfEmpty: 4,
  scan: [5, 8, 10],
  scanOfEmpty: [],
  takeWhile: [5, 3],
  takeWhileStops: [5],
  dropWhile: [3, 2],
  dropWhileAll: [],
  splitWhile: [[5], [3, 2]],
  chunk: [[1, 1], [2], [3, 3]],
  chunkOfEmpty: [],
  flatMap: [5, 5, 3, 3, 2, 2],
  reduce: 10,
  reduceOfEmpty: null,
  range: 6,
  rangeDown: '321',
  rangeEqualEnds: 9,
  compactOfMap: [5, 3],
};

/** The example project with the fake CRM in place of its movements, and `program` its one file. */
function dealsProject(program: string): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/crm');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'deals_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: crm\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/lists.mvt'), program);
  return dir;
}

function runId(out: string): string {
  const id = /^run (\S+) /m.exec(out)?.[1];
  assert.ok(id !== undefined, out);
  return id;
}

test('every list built in that takes a function checks clean, runs, and answers as Gleam does at its edges', () => {
  const dir = dealsProject(LISTS);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, / 0 error\(s\)/);
  const ran = lf(dir, 'run', 'lists');
  assert.equal(ran.code, 0, ran.out);
  const shown = lf(dir, 'runs', 'show', runId(ran.out), '--json');
  assert.equal(shown.code, 0, shown.out);
  const run = (JSON.parse(shown.out) as { run: { status: string; returned: { value: unknown } } }).run;
  assert.equal(run.status, 'completed', shown.out);
  assert.deepEqual(run.returned.value, ANSWERS);
});

const PARKS = `${HEADER}function lists(run: <manual-[:Invocations]->>) {
  names = crm-[d:Deals ORDER BY d.Amount DESC]-> {
    return d.Name
  }
  return List.indexMap(names, (x, i) => {
    if (i == 1) {
      await sleep(1h)
    }
    return "\${i}:\${x}"
  })
}

listen to manual-[:Invocations]-> fire lists
`;

test('a run that parks inside List.indexMap resumes to the same answer', () => {
  const dir = dealsProject(PARKS);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const ran = lf(dir, 'run', 'lists');
  assert.equal(ran.code, 0, ran.out);
  assert.match(ran.out, /lists parked/);
  const id = runId(ran.out);
  const resumed = lf(dir, 'resume', id);
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, /lists completed/);
  const shown = lf(dir, 'runs', 'show', id, '--json');
  assert.equal(shown.code, 0, shown.out);
  const run = (JSON.parse(shown.out) as { run: { status: string; returned: { value: unknown } } }).run;
  assert.equal(run.status, 'completed', shown.out);
  assert.deepEqual(run.returned.value, ANSWERS.indexMap);
});

const WRONG = `${HEADER}function wrong(run: <manual-[:Invocations]->>) {
  xs = [1, 2, 3]
  a = map(xs, (x, i?) => i)
  b = List.foldRight(xs, (carried, x) => carried + x, 0)
  c = List.fold_until(xs, (carried, x) => {
    return { value: carried, done: true }
  }, 0)
  d = enumerate(xs)
  return a
}

listen to manual-[:Invocations]-> fire wrong
`;

test('a position asked of map, and another language spelling of a list built in, are refused with the built in meant', () => {
  const dir = dealsProject(WRONG);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  const said = (line: number, code: string, words: string) =>
    assert.ok(new RegExp(`lists\\.mvt:${line}:[^\\n]*${code}[^\\n]*`).test(checked.out) && checked.out.includes(words), `${line}: ${words}\n${checked.out}`);
  said(5, 'MOV_COLLECTION_OP_ARITY', '`List.indexMap');
  said(6, 'MOV_V5_UNKNOWN_MEMBER', '`List` has no member `foldRight`');
  said(6, 'MOV_V5_UNKNOWN_MEMBER', '`List.reduceRight');
  said(7, 'MOV_V5_UNKNOWN_MEMBER', 'did you mean `List.foldUntil`?');
  said(10, 'MOV_FUNCTION_UNKNOWN', '`List.indexMap');
});
