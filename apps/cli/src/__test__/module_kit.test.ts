// The module test kit's own tests, run against the fixture module
// (test-modules/kit-fixture) and its fake, with the real `listen-fire` binary.
// Run with LF_MODULES_DIR set to test-modules.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { copyFileSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';

import { lf as lfSync } from './example';
import { lf, ok } from './interactive';

const REPO = resolve(__dirname, '../../../..');
const FIXTURE = join(REPO, 'test-modules/kit-fixture');
const TOKEN = 'kit-fixture-token';

interface RunningFake {
  /** `http://127.0.0.1:<port>/v1` */
  url: string;
  stop(): void;
}

/** The fixture's fake, started as the module's own `lf.kit.fake` command line does. */
async function startFake(env: Record<string, string> = {}): Promise<RunningFake> {
  const child = spawn('node', ['--require', 'tsx/cjs', 'fake.ts'], { cwd: FIXTURE, env: { ...process.env, ...env }, stdio: ['ignore', 'pipe', 'inherit'] });
  const url = await new Promise<string>((done, fail) => {
    child.once('exit', () => fail(new Error('the fake exited before it listened')));
    createInterface({ input: child.stdout }).on('line', (line) => {
      if (line.startsWith('listening ')) done(line.slice('listening '.length).trim());
    });
  });
  return { url, stop: () => child.kill('SIGKILL') };
}

/** A new project with the fixture connected to `fake` and its write program in place. */
async function fixtureProject(fake: RunningFake): Promise<string> {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-kit-')), 'proj');
  assert.equal(lfSync(join(dir, '..'), 'init', 'proj').code, 0);
  await ok(lf(dir, ['connect', '@lf/kit-fixture', '--yes', '--base-url', fake.url]));
  await ok(lf(dir, ['credential', 'add', '--module', '@lf/kit-fixture', 'kit_test'], { answers: [TOKEN] }));
  copyFileSync(join(FIXTURE, 'kit-writes/create_thing.mvt'), join(dir, 'movements/create_thing.mvt'));
  return dir;
}

test('the fixture connects, checks and runs against its fake', async () => {
  const fake = await startFake();
  try {
    const dir = await fixtureProject(fake);
    const checked = lfSync(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const ran = lfSync(dir, 'run', 'create_thing', '--json');
    assert.equal(ran.code, 0, ran.out);
    const { runs } = JSON.parse(ran.out) as { runs: Array<{ writeRecords: Array<{ recordType: string }> }> };
    assert.equal(runs[0]!.writeRecords[0]!.recordType, 'Thing');
  } finally {
    fake.stop();
  }
});
