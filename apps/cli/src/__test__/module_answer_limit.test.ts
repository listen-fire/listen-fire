// One answer from a module is refused above lf.yaml's `maxAnswerBytes` (default
// 16 MiB). The fake module (answer_shape_module) answers 17 MiB of records to a
// walk of its `Notes` when a `big` file sits beside it.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { appendFileSync, copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

const PROGRAM = `questions = connect #questions

function go(run: <manual-[:Invocations]->>) {
  ids = questions-[n:Notes]-> {
    return n.Id
  }
  fail("read the notes")
}

listen to manual-[:Invocations]-> fire go
`;

function notes(settings?: string): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/questions');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'answer_shape_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'big'), '');
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: questions\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/go.mvt'), PROGRAM);
  if (settings !== undefined) appendFileSync(join(dir, 'lf.yaml'), `\n${settings}\n`);
  return dir;
}

test('an answer past 16 MiB fails the run by name', () => {
  const dir = notes();
  const run = lf(dir, 'run', 'go');
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes(
      '"questions" answered getRelated with more than 16777216 bytes, the most one answer may be (lf.yaml\'s maxAnswerBytes). Read fewer records at a time (a LIMIT, a narrower WHERE), or raise maxAnswerBytes.',
    ),
    run.out,
  );
});

test('maxAnswerBytes raised lets it through', () => {
  const dir = notes('maxAnswerBytes: 33554432');
  const run = lf(dir, 'run', 'go');
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('read the notes'), run.out);
  assert.ok(!run.out.includes('maxAnswerBytes'), run.out);
});

test('maxAnswerBytes of 0, or text, refuses the project by name', () => {
  for (const value of ['0', '-1', '1.5', '"16MiB"', 'lots']) {
    const dir = notes(`maxAnswerBytes: ${value}`);
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 1, `${value}: ${checked.out}`);
    assert.ok(
      checked.out.includes('lf.yaml: maxAnswerBytes: a whole number, at least 1, of the bytes one answer from a module may be (default 16777216)'),
      `${value}: ${checked.out}`,
    );
  }
});
