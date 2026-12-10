// The module test kit run on two real modules: the pilot's Pipedrive module
// (test-modules/pipedrive, its fake written by hand) and the shipped Airtable
// module (OAuth sign in, types read from the account). What the kit finds is
// for a person to read, so these tests hold only that the kit runs to the end:
// an exit of 0 or 1, never 2 or a crash, and a report that parses. Each prints
// the report.
//
// Not in the default test set (`pnpm test:proof`): each builds its module's
// WebAssembly file when it is missing, and Airtable's run waits out a
// declared 30 second "slow down" twice, so it takes about two minutes.

import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lfBinary } from '../lf_bin';

const REPO = resolve(__dirname, '../../../../..');

interface Proof {
  /** The folder of modules the kit finds the module in. */
  modules: string;
  module: string;
  /** The module's folder under `modules`, and its package's name for building. */
  folder: string;
  pkg: string;
  component: string;
}

function built(proof: Proof): void {
  if (existsSync(join(proof.modules, proof.folder, proof.component))) return;
  const build = spawnSync('corepack', ['pnpm', '--filter', proof.pkg, 'build:component'], { cwd: REPO, encoding: 'utf8' });
  assert.equal(build.status, 0, `${proof.pkg} build:component: ${build.stdout}${build.stderr}`);
}

/** `listen-fire modules test <module>`, its text report printed as it comes. */
function kit(proof: Proof): Promise<{ code: number | null; signal: NodeJS.Signals | null; out: string }> {
  const child = spawn(lfBinary(), ['modules', 'test', proof.module], { cwd: REPO, env: { ...process.env, LF_MODULES_DIR: proof.modules }, stdio: ['ignore', 'pipe', 'inherit'] });
  let out = '';
  child.stdout.on('data', (chunk: Buffer) => {
    out += chunk.toString('utf8');
    process.stdout.write(chunk);
  });
  return new Promise((done) => child.once('close', (code, signal) => done({ code, signal, out })));
}

async function runsToTheEnd(proof: Proof): Promise<void> {
  built(proof);
  const ran = await kit(proof);
  assert.equal(ran.signal, null, `the kit was killed by ${ran.signal}:\n${ran.out}`);
  assert.ok(ran.code === 0 || ran.code === 1, `the kit exited ${ran.code}:\n${ran.out}`);
  assert.match(ran.out, new RegExp(`^${proof.module} tested by listen-fire `));
  const report: unknown = JSON.parse(readFileSync(join(proof.modules, proof.folder, 'kit-report.json'), 'utf8'));
  assert.ok(typeof report === 'object' && report !== null && Reflect.get(report, 'module') === proof.module, 'kit-report.json names the module');
}

test('the kit runs to the end on Pipedrive', { timeout: 10 * 60_000 }, () =>
  runsToTheEnd({ modules: join(REPO, 'test-modules'), module: '@lf/pipedrive', folder: 'pipedrive', pkg: './test-modules/pipedrive', component: 'dist/pipedrive.wasm' }),
);

test('the kit runs to the end on Airtable', { timeout: 10 * 60_000 }, () =>
  runsToTheEnd({ modules: join(REPO, 'modules'), module: '@lf/airtable', folder: 'airtable', pkg: '@listen-fire/airtable', component: 'dist/airtable.wasm' }),
);
