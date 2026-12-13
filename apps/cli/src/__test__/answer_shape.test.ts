// An answer typed by the node a write names, through `listen-fire check`. A
// module's edge may say that what lands on it is typed by the node one field of
// the write names (`answerShapeFrom`): the fake module (answer_shape_module)
// has such an edge, `Answers` off a `Question` written with `Fields: Refund`.
// Nothing in the checker knows a module: the edge names the field.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

const PROGRAM = `questions = connect #questions

node Refund {
  Approve: <boolean>
  Note: <text | null>
}

function ask(run: <manual-[:Invocations]->>) {
  question = write questions-[:Questions]-> { Title: "Approve the refund?", Fields: Refund }
  r = race(
    () => { return await question-[:Answers]-> },
    () => { await sleep(1d) },
  )
  answer = r[0]
  if (answer == null) { fail("nobody answered within a day") }
  if (answer.Approve) { fail("approved") }
}

listen to manual-[:Invocations]-> fire ask
`;

function questions(program: string): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/questions');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'answer_shape_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: questions\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/questions.mvt'), program);
  return dir;
}

test('listen-fire check types the answer by the node the write names', () => {
  const dir = questions(PROGRAM);
  const clean = lf(dir, 'check');
  assert.equal(clean.code, 0, clean.out);

  // The race's slot holds the answer as its arm returned it, typed by Refund.
  const guard = '  if (answer == null) { fail("nobody answered within a day") }\n';
  assert.ok(PROGRAM.includes(guard));
  writeFileSync(join(dir, 'movements/questions.mvt'), PROGRAM.replace(guard, `${guard}  if (answer.Note == 1) { fail("no") }\n  if (r[0].Missing == "x") { fail("no") }\n`));
  const said = lf(dir, 'check');
  assert.equal(said.code, 1, said.out);
  assert.match(said.out, /MOV_COMPARE_TYPE_MISMATCH .*Can't compare a text to a number/);
  assert.match(said.out, /MOV_UNKNOWN_PROPERTY .*has no field 'Missing'/);

  writeFileSync(join(dir, 'movements/questions.mvt'), PROGRAM.replace('Fields: Refund', 'Fields: { Approve: true }'));
  const unshaped = lf(dir, 'check');
  assert.equal(unshaped.code, 1, unshaped.out);
  assert.match(unshaped.out, /MOV_ANSWER_SHAPE .*'Fields' names the answer's shape: a node declared in this file/);
});
