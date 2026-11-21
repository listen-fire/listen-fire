// A listen fires a function another file declares, through the listening
// file's import of it (movements/imported_fire): `main` listens to the CRM's
// companies and fires `welcome` from `lib/welcome`, which words its writes
// with `lib/greeting`'s function and sleeps between them; `by_hand` fires
// `lib/greeting`'s `croak` under the name it imports it by, `frog`. Each runs
// in its library, parks and resumes there.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { companies, lf, project } from './example';

test('listen-fire check and listens: a listen firing an imported function checks and is watched', () => {
  const dir = project('imported_fire');
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, /4 file\(s\), 0 error\(s\)/);
  const listens = lf(dir, 'listens');
  assert.equal(listens.code, 0, listens.out);
  assert.match(listens.out, /^main:welcome — crm-\[:Company\]-> — .* — ok$/m);
  assert.match(listens.out, /^by_hand:frog — manual-\[:Invocations\]-> — /m);
});

test('listen-fire run --event: the imported function runs in its library, parks on its sleep, and listen-fire resume finishes it', () => {
  const dir = project('imported_fire');
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /main:welcome parked — 1 write\(s\)/);
  assert.deepEqual(companies(dir), ['Welcome Vireo Robotics']);

  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const resumed = lf(dir, 'resume', runId);
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, /main:welcome completed/);
  assert.deepEqual(companies(dir), ['Welcome Vireo Robotics', 'Follow up Vireo Robotics']);
  const shown = JSON.parse(lf(dir, 'runs', 'show', runId, '--json').out) as { run: { status: string; writes: number } };
  assert.deepEqual([shown.run.status, shown.run.writes], ['completed', 2]);
});

test('listen-fire run <name>: an aliased import is fired by the name the listening file gives it', () => {
  const dir = project('imported_fire');
  const run = lf(dir, 'run', 'frog', '--text', 'hop');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /by_hand:frog completed/);
  assert.match(run.out, /returned "ribbit hop"/);
});
