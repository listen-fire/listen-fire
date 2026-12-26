// The list built ins modelled on Gleam's `list` that never look inside their
// members (List.take, List.zip, List.permutations and the rest), each with its
// edges, through the real tool: a project over a fake CRM whose `Deals` have a
// `Name` and an `Amount` (deals_module), `listen-fire check`, `listen-fire run`,
// and the run's answer read back with `listen-fire runs show`. A list that
// comes from a walk with no ORDER BY has no order to cut by, and a spelling of
// another language is answered with the built in it means.

import './no_module_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

const HEADER = `crm = connect #crm

`;

const LISTS = `${HEADER}function lists(run: <manual-[:Invocations]->>) {
  xs = [1, 2, 3, 4]
  ragged = [[1, 2, 3], [101, 102], [201, 202, 203]]
  pairs = [["a", 1], ["b", 2], ["a", 3]]
  top = crm-[d:Deals ORDER BY d.Amount DESC]-> {
    return d.Name
  }
  return {
    take: List.take(xs, 2),
    takeNone: List.take(xs, 0),
    takeNegative: List.take(xs, -1),
    takePastCount: List.take(xs, 9),
    takeOfNames: List.take(top, 2),
    drop: List.drop(xs, 2),
    dropNone: List.drop(xs, 0),
    dropPastCount: List.drop(xs, 9),
    rest: List.rest(xs),
    restOfOne: List.rest([1]),
    restOfNone: List.rest([]),
    reverse: List.reverse(xs),
    split: List.split(xs, 1),
    splitAtZero: List.split(xs, 0),
    splitPastCount: List.split(xs, 9),
    zip: List.zip([1, 2, 3], ["a", "b"]),
    strictZip: List.strictZip([1, 2], ["a", "b"]),
    strictZipOfDifferentLengths: List.strictZip([1, 2, 3], ["a", "b"]),
    unzip: List.unzip([[1, "a"], [2, "b"]]),
    unzipOfNone: List.unzip([]),
    transpose: List.transpose([[1, 2, 3], [4, 5, 6]]),
    transposeRagged: List.transpose(ragged),
    interleave: List.interleave([[1, 2], [101, 102], [201, 202]]),
    interleaveUneven: List.interleave([[1, 2, 3], [10]]),
    intersperse: List.intersperse(xs, 0),
    intersperseOfOne: List.intersperse([1], 0),
    window: List.window(xs, 2),
    windowPastCount: List.window(xs, 9),
    windowBy2: List.windowBy2(xs),
    windowBy2OfOne: List.windowBy2([1]),
    sizedChunk: List.sizedChunk([1, 2, 3, 4, 5], 2),
    repeat: List.repeat("a", 3),
    repeatNone: List.repeat("a", 0),
    combinations: List.combinations([1, 2, 3], 2),
    combinationsOfSizeZero: List.combinations([1, 2, 3], 0),
    combinationsPastCount: List.combinations([1, 2, 3], 4),
    combinationPairs: List.combinationPairs([1, 2, 3]),
    combinationPairsOfOne: List.combinationPairs([1]),
    permutations: List.permutations([1, 2, 3]),
    permutationsOfNone: List.permutations([]),
    flatten: List.flatten([[1, 2], [3], []]),
    keyFind: List.keyFind(pairs, "b"),
    keyFindOfNone: List.keyFind(pairs, "z"),
    keyFilter: List.keyFilter(pairs, "a"),
    keyFilterOfNone: List.keyFilter(pairs, "z"),
    keyPop: List.keyPop(pairs, "a"),
    keyPopOfNone: List.keyPop(pairs, "z"),
    keySet: List.keySet(pairs, "a", 9),
    keySetAdds: List.keySet(pairs, "z", 9),
  }
}

listen to manual-[:Invocations]-> fire lists
`;

const ANSWERS = {
  take: [1, 2],
  takeNone: [],
  takeNegative: [],
  takePastCount: [1, 2, 3, 4],
  takeOfNames: ['Osprey', 'Kestrel'],
  drop: [3, 4],
  dropNone: [1, 2, 3, 4],
  dropPastCount: [],
  rest: [2, 3, 4],
  restOfOne: [],
  restOfNone: null,
  reverse: [4, 3, 2, 1],
  split: [[1], [2, 3, 4]],
  splitAtZero: [[], [1, 2, 3, 4]],
  splitPastCount: [[1, 2, 3, 4], []],
  zip: [[1, 'a'], [2, 'b']],
  strictZip: [[1, 'a'], [2, 'b']],
  strictZipOfDifferentLengths: null,
  unzip: [[1, 2], ['a', 'b']],
  unzipOfNone: [[], []],
  transpose: [[1, 4], [2, 5], [3, 6]],
  transposeRagged: [[1, 101, 201], [2, 102, 202], [3, 203]],
  interleave: [1, 101, 201, 2, 102, 202],
  interleaveUneven: [1, 10, 2, 3],
  intersperse: [1, 0, 2, 0, 3, 0, 4],
  intersperseOfOne: [1],
  window: [[1, 2], [2, 3], [3, 4]],
  windowPastCount: [],
  windowBy2: [[1, 2], [2, 3], [3, 4]],
  windowBy2OfOne: [],
  sizedChunk: [[1, 2], [3, 4], [5]],
  repeat: ['a', 'a', 'a'],
  repeatNone: [],
  combinations: [[1, 2], [1, 3], [2, 3]],
  combinationsOfSizeZero: [[]],
  combinationsPastCount: [],
  combinationPairs: [[1, 2], [1, 3], [2, 3]],
  combinationPairsOfOne: [],
  permutations: [[1, 2, 3], [1, 3, 2], [2, 1, 3], [2, 3, 1], [3, 1, 2], [3, 2, 1]],
  permutationsOfNone: [[]],
  flatten: [1, 2, 3],
  keyFind: 2,
  keyFindOfNone: null,
  keyFilter: [1, 3],
  keyFilterOfNone: [],
  keyPop: [1, [['b', 2], ['a', 3]]],
  keyPopOfNone: null,
  keySet: [['a', 9], ['b', 2], ['a', 3]],
  keySetAdds: [['a', 1], ['b', 2], ['a', 3], ['z', 9]],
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

test('every list built in checks clean, runs, and answers as Gleam does at its edges', () => {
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

// The list functions never look inside a member, so a list of deals is cut as
// a list of numbers is, and what comes out is still deals: a field read off
// one, a map over them, and the plain records a walk's block answers.
const RECORDS = `${HEADER}function records(run: <manual-[:Invocations]->>) {
  deals = crm-[d:Deals ORDER BY d.Amount DESC]->
  top = List.take(deals, 3)
  best = first(top)
  rows = crm-[d:Deals ORDER BY d.Amount DESC]-> {
    return { name: d.Name, amount: d.Amount }
  }
  return {
    top: map(top, (d) => d.Name),
    bestAmount: best?.Amount,
    two: map(List.take(deals, 2), (d) => d.Name),
    reversed: map(List.reverse(deals), (d) => d.Name),
    pairs: map(List.windowBy2(deals), (p) => p[0].Amount - p[1].Amount),
    firstRow: List.take(rows, 1),
  }
}

listen to manual-[:Invocations]-> fire records
`;

test('a list of deals is cut as a list of numbers is, and what comes out is still deals', () => {
  const dir = dealsProject(RECORDS);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, / 0 error\(s\)/);
  const ran = lf(dir, 'run', 'records');
  assert.equal(ran.code, 0, ran.out);
  const shown = lf(dir, 'runs', 'show', runId(ran.out), '--json');
  assert.equal(shown.code, 0, shown.out);
  const run = (JSON.parse(shown.out) as { run: { status: string; returned: { value: unknown } } }).run;
  assert.equal(run.status, 'completed', shown.out);
  assert.deepEqual(run.returned.value, {
    top: ['Osprey', 'Kestrel', 'Vireo'],
    bestAmount: 5,
    two: ['Osprey', 'Kestrel'],
    reversed: ['Vireo', 'Kestrel', 'Osprey'],
    pairs: [2, 1],
    firstRow: [{ name: 'Osprey', amount: 5 }],
  });
});

const UNORDERED = `${HEADER}function unordered(run: <manual-[:Invocations]->>) {
  names = crm-[d:Deals]-> {
    return d.Name
  }
  a = List.take(names, 2)
  b = List.reverse(names)
  c = List.window(names, 2)
  d = List.flatten([names])
  e = List.combinations(names, 2)
  f = List.repeat(names, 2)
  deals = crm-[x:Deals]->
  g = List.take(deals, 2)
  return a
}

listen to manual-[:Invocations]-> fire unordered
`;

test('a list from a walk with no ORDER BY has no order to cut by, so List.take and the like are refused', () => {
  const dir = dealsProject(UNORDERED);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  const refused = (line: number, call: string) =>
    assert.ok(
      new RegExp(`lists\\.mvt:${line}:[^\\n]*MOV_FOLD_NEEDS_ORDER ${call} [^\\n]*no particular order[^\\n]*Order the traversal it came from[^\\n]*sort the list`).test(checked.out),
      `${line}: ${call}\n${checked.out}`,
    );
  refused(7, 'List.take');
  refused(8, 'List.reverse');
  refused(9, 'List.window');
  refused(14, 'List.take');
  // These take any list: a members' order is not read.
  assert.ok(!/lists\.mvt:(10|11|12):[^\n]*MOV_FOLD_NEEDS_ORDER/.test(checked.out), checked.out);
});

const WRONG = `${HEADER}function wrong(run: <manual-[:Invocations]->>) {
  xs = [1, 2, 3]
  a = Text.take(xs, 2)
  b = take(xs, 2)
  c = List.tail(xs)
  d = List.flat(xs)
  e = List.reversed(xs)
  f = List.key_find([["a", 1]], "a")
  g = List.sized_chunk(xs, 2)
  return a
}

listen to manual-[:Invocations]-> fire wrong
`;

test('another language spelling of a list built in is refused with the built in it means', () => {
  const dir = dealsProject(WRONG);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  const said = (line: number, code: string, message: string) =>
    assert.ok(checked.out.includes(`lists.mvt:${line}:`) && checked.out.includes(`${code} ${message}`), `${line}: ${message}\n${checked.out}`);
  said(5, 'MOV_V5_UNKNOWN_MEMBER', '`Text` has no member `take` — did you mean `List.take`?');
  said(6, 'MOV_FUNCTION_UNKNOWN', "Unknown function 'take' — did you mean `List.take`?");
  said(7, 'MOV_V5_UNKNOWN_MEMBER', '`List` has no member `tail` — drop the first member of a list with `List.rest(list)`');
  said(8, 'MOV_V5_UNKNOWN_MEMBER', '`List` has no member `flat` — join the lists of a list into one with `List.flatten(lists)`');
  said(9, 'MOV_V5_UNKNOWN_MEMBER', '`List` has no member `reversed` — turn a list around with `List.reverse(list)`');
  said(10, 'MOV_V5_UNKNOWN_MEMBER', '`List` has no member `key_find` — did you mean `List.keyFind`?');
  said(11, 'MOV_V5_UNKNOWN_MEMBER', '`List` has no member `sized_chunk` — did you mean `List.sizedChunk`?');
});

const PERMUTED = `${HEADER}function permuted(run: <manual-[:Invocations]->>) {
  return List.permutations([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])
}

listen to manual-[:Invocations]-> fire permuted
`;

test('permutations of 12 members fails the run with the collection limit before building the answer', () => {
  const dir = dealsProject(PERMUTED);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const ran = lf(dir, 'run', 'permuted');
  assert.equal(ran.code, 1, ran.out);
  assert.ok(ran.out.includes('MOVENG_LIMIT_COLLECTION_SIZE'), ran.out);
  assert.ok(ran.out.includes('List.permutations'), ran.out);
});

const SIZES = `${HEADER}function sizes(run: <manual-[:Invocations]->>) {
  size = Number.max(0, 0)
  return List.window([1, 2, 3], size)
}

listen to manual-[:Invocations]-> fire sizes
`;

test('a window of a size below 1 fails the run, naming the size', () => {
  const dir = dealsProject(SIZES);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const ran = lf(dir, 'run', 'sizes');
  assert.equal(ran.code, 1, ran.out);
  assert.ok(ran.out.includes('List.window') && ran.out.includes('size') && ran.out.includes('at least 1'), ran.out);
});
