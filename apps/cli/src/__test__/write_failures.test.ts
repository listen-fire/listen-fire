// A failed run says whether the write it failed on was applied: the module
// answers a failed write `write_not_applied` or `write_may_have_applied` (or
// refuses the credential), and `run --json` and `runs show --json` carry it
// as `writeFailed`. Driven through the real binary against a module whose
// writes fail by the text they are handed (write_failures_module).

import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';
import { stringify } from 'yaml';

import { lf, project } from './example';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');
const MODULE_KIT = join(REPO, 'packages/module-kit');

/** The example project with the failing module installed and one program,
 *  `note`, whose body is `body`. */
function failingProject(body: string): string {
  const dir = project();
  rmSync(join(dir, 'movements'), { recursive: true });
  mkdirSync(join(dir, 'movements'));
  const failing = join(dir, 'externals/failing');
  mkdirSync(failing, { recursive: true });
  copyFileSync(resolve(__dirname, 'write_failures_module/failing.ts'), join(failing, 'failing.ts'));
  writeFileSync(join(failing, 'lf-external.yaml'), stringify({ name: 'failing', kind: 'adapter', module: './failing.ts', env: { LF_TEST_MODULE_KIT: MODULE_KIT } }));
  writeFileSync(
    join(dir, 'movements/note.mvt'),
    `import { failing } from adapters\n\nf = connect failing\n\nfunction note(run: <manual-[:Invocations]->>) {\n  ${body}\n}\n\nlisten to manual-[:Invocations]-> fire note\n`,
  );
  return dir;
}

const writing = (text: string) => `write f-[:Notes]-> { Text: "${text}" }`;

interface Ran {
  runs: Array<{ runId: string; status: string; writeFailed: unknown }>;
}

interface Shown {
  run: { status: string; writeFailed: unknown; attempts: Array<{ writeFailed: unknown }> };
}

/** `run note --json`, and `runs show --json` of the run it made. */
function failedRun(body: string): { ran: Ran; shown: Shown } {
  const dir = failingProject(body);
  const run = lf(dir, 'run', 'note', '--json');
  assert.equal(run.code, 1, run.out);
  const ran = JSON.parse(run.out) as Ran;
  const shown = lf(dir, 'runs', 'show', ran.runs[0]!.runId, '--json');
  assert.equal(shown.code, 0, shown.out);
  return { ran, shown: JSON.parse(shown.out) as Shown };
}

test('a write the vendor refused says it was not applied', () => {
  const { shown } = failedRun(writing('not applied'));
  assert.equal(shown.run.status, 'failed');
  assert.equal(shown.run.writeFailed, 'notApplied');
  assert.equal(shown.run.attempts[0]!.writeFailed, 'notApplied');
});

test('a write whose answer was lost says it may have been applied', () => {
  const { ran, shown } = failedRun(writing('maybe'));
  assert.equal(shown.run.status, 'failed');
  assert.equal(shown.run.writeFailed, 'mayHaveApplied');
  assert.equal(shown.run.attempts[0]!.writeFailed, 'mayHaveApplied');
  assert.equal(ran.runs[0]!.writeFailed, 'mayHaveApplied');
});

test('a refused credential on a write says it was not applied', () => {
  const { shown } = failedRun(writing('refused'));
  assert.equal(shown.run.status, 'failed');
  assert.equal(shown.run.writeFailed, 'notApplied');
});

test('a run that failed elsewhere has no write failure', () => {
  const { ran, shown } = failedRun('fail("x")');
  assert.equal(shown.run.status, 'failed');
  assert.equal(shown.run.writeFailed, null);
  assert.equal(shown.run.attempts[0]!.writeFailed, null);
  assert.equal(ran.runs[0]!.writeFailed, null);
});
