// The report at deploy, through the real `listen-fire`: a run parks on a sleep
// before its `fire`, the project's text changes, and `check` says which waiting
// runs would fail at that fire. Runs are parked by hand (`listen-fire run`),
// never served, so nothing else touches the text between park and check.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { lf, project } from './example';

// A workspace-built listen-fire finds its bundled modules beside its own
// (canonical) path; a worktree's listen-fire may be the main checkout's, so the
// modules and serve-module this tree holds are named.
const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

interface Diagnostic {
  code: string;
  severity: string;
  file: string;
  span: { line: number; column: number };
  message: string;
  runs?: string[];
  fails?: string;
}

/** The run of `main` in `file`, parked on its sleep: its id. */
function parked(dir: string, file: string): string {
  const run = lf(dir, 'run', 'main');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, new RegExp(`${file}:main parked`));
  const runId = /^run (\S+) /m.exec(run.out)?.[1];
  assert.ok(runId !== undefined, run.out);
  return runId;
}

function rewrite(dir: string, file: string, edit: (text: string) => string): void {
  const path = join(dir, 'movements', file);
  const before = readFileSync(path, 'utf8');
  const after = edit(before);
  assert.notEqual(after, before, `the rewrite of ${file} changed nothing`);
  writeFileSync(path, after);
}

/** `check` as a person reads it, and as `--json` gives it: both exit 0. */
function checked(dir: string): { lines: string[]; waiting: Diagnostic[]; summary: string } {
  const text = lf(dir, 'check');
  assert.equal(text.code, 0, text.out);
  const json = lf(dir, 'check', '--json');
  assert.equal(json.code, 0, json.out);
  const doc = JSON.parse(json.out) as { ok: boolean; errors: number; diagnostics: Diagnostic[] };
  assert.equal(doc.ok, true);
  assert.equal(doc.errors, 0);
  const lines = text.out.split('\n').filter((line) => line.includes(' MOV_WAITING_'));
  const waiting = doc.diagnostics.filter((d) => d.code.startsWith('MOV_WAITING_'));
  assert.equal(lines.length, waiting.length, text.out);
  return { lines, waiting, summary: text.out.trim().split('\n').at(-1) ?? '' };
}

/** Decide stops taking text where the run's old text hands it some. */
const decideTakesANumber = (text: string) => text.replace('d: <text>', 'd: <number>').replace('fire Decide("osprey", go.Text)', 'fire Decide("osprey", 1)');

test('a function that stopped taking what a waiting run holds is warned about', () => {
  const dir = project('waiting_fire');
  const runId = parked(dir, 'waiting_fire');
  rewrite(dir, 'waiting_fire.mvt', decideTakesANumber);
  const { lines, waiting, summary } = checked(dir);
  assert.equal(lines.length, 1);
  assert.match(lines[0]!, /waiting_fire\.mvt:3:1 warning MOV_WAITING_FIRE 1 waiting run may fail at `fire Decide`: /);
  assert.match(lines[0]!, /can be text/);
  assert.match(lines[0]!, /takes `number`/);
  assert.ok(lines[0]!.endsWith(`(run ${runId})`), lines[0]);
  assert.equal(summary, '1 file(s), 0 error(s)');
  assert.equal(waiting[0]!.severity, 'warning');
  assert.deepEqual(waiting[0]!.runs, [runId]);
  assert.equal(waiting[0]!.fails, 'MOVENG_FIRE_MISFIT');
  assert.deepEqual(waiting[0]!.span.line, 3);
});

test('a function that is gone is warned about at the top of its file', () => {
  const dir = project('waiting_fire');
  const runId = parked(dir, 'waiting_fire');
  rewrite(dir, 'waiting_fire.mvt', (text) =>
    text.replace(/function Decide[^]*?\n}\n\n/, '').replace('  fire Decide("osprey", go.Text)\n', '  await sleep(1s)\n'),
  );
  const { lines, waiting } = checked(dir);
  assert.equal(lines.length, 1);
  assert.match(lines[0]!, /waiting_fire\.mvt:1:1 warning MOV_WAITING_FIRE 1 waiting run may fail at `fire Decide`: .*no longer declared/);
  assert.deepEqual(waiting[0]!.runs, [runId]);
  assert.equal(waiting[0]!.fails, 'MOVENG_FIRE_MISSING');
});

test('a run whose fire is behind it is not warned about', () => {
  const dir = project('waiting_fire_passed');
  parked(dir, 'waiting_fire_passed');
  rewrite(dir, 'waiting_fire_passed.mvt', (text) => text.replace('d: <text>', 'd: <number>').replace('fire Decide("osprey", go.Text)', 'fire Decide("osprey", 1)'));
  const { lines } = checked(dir);
  assert.deepEqual(lines, []);
});

test('two waiting runs make one warning that counts them', () => {
  const dir = project('waiting_fire');
  const first = parked(dir, 'waiting_fire');
  const second = parked(dir, 'waiting_fire');
  rewrite(dir, 'waiting_fire.mvt', decideTakesANumber);
  const { lines, waiting } = checked(dir);
  assert.equal(lines.length, 1);
  assert.match(lines[0]!, /MOV_WAITING_FIRE 2 waiting runs may fail at `fire Decide`: /);
  assert.match(lines[0]!, /\(runs \S+, \S+\)$/);
  assert.deepEqual([...(waiting[0]!.runs ?? [])].sort(), [first, second].sort());
});

test('more than three waiting runs name three and count the rest', () => {
  const dir = project('waiting_fire');
  const runs = [1, 2, 3, 4, 5].map(() => parked(dir, 'waiting_fire'));
  rewrite(dir, 'waiting_fire.mvt', decideTakesANumber);
  const { lines, waiting } = checked(dir);
  assert.equal(lines.length, 1);
  assert.match(lines[0]!, /MOV_WAITING_FIRE 5 waiting runs may fail at `fire Decide`: .* \(runs \S+, \S+, \S+ and 2 more\)$/);
  assert.deepEqual([...(waiting[0]!.runs ?? [])].sort(), [...runs].sort());
});

test('a project that never ran says nothing and keeps no state file', () => {
  const dir = project('waiting_fire');
  const check = lf(dir, 'check');
  assert.equal(check.code, 0, check.out);
  assert.equal(check.out.trim(), '1 file(s), 0 error(s)');
  assert.equal(existsSync(join(dir, '.lf', 'state.db')), false, 'check created a state file');
  const json = lf(dir, 'check', '--json');
  assert.equal(json.out.trim(), '{"ok":true,"files":1,"errors":0,"diagnostics":[]}');
  assert.equal(existsSync(join(dir, '.lf', 'state.db')), false);
});

test('a project with no state folder gets only the folder every command makes, and no state file in it', () => {
  const dir = project('waiting_fire');
  rmSync(join(dir, '.lf'), { recursive: true });
  const check = lf(dir, 'check');
  assert.equal(check.code, 0, check.out);
  assert.equal(check.out.trim(), '1 file(s), 0 error(s)');
  // `.lf` itself is made by loading the project, for every command (project.rs).
  assert.deepEqual(existsSync(join(dir, '.lf')) ? readdirSync(join(dir, '.lf')) : [], []);
});

test('a fired function in a library that changed is warned about in the library', () => {
  const dir = project('waiting_fire_library');
  const runId = parked(dir, 'waiting_fire_library');
  rewrite(dir, 'lib/decide.mvt', (text) => text.replace('d: <text>', 'd: <number>'));
  rewrite(dir, 'waiting_fire_library.mvt', (text) => text.replace('go.Text', '1'));
  const { lines, waiting } = checked(dir);
  assert.equal(lines.length, 1);
  assert.match(lines[0]!, /lib\/decide\.mvt:1:\d+ warning MOV_WAITING_FIRE 1 waiting run may fail at `fire Decide`: /);
  assert.deepEqual(waiting[0]!.runs, [runId]);
});

test('a store that cannot be reached is one line on stderr and changes nothing else', () => {
  const dir = project('waiting_fire');
  parked(dir, 'waiting_fire');
  rewrite(dir, 'waiting_fire.mvt', decideTakesANumber);
  const check = lf(dir, 'check', '--store', 'postgres://nobody@127.0.0.1:1/none');
  assert.equal(check.code, 0, check.out);
  const said = check.out.split('\n').filter((line) => line.startsWith('waiting runs were not compared: '));
  assert.equal(said.length, 1, check.out);
  assert.doesNotMatch(check.out, /MOV_WAITING_/);
  assert.match(check.out, /1 file\(s\), 0 error\(s\)/);
});

test('two files that each fire a Decide of their own: only the changed one is warned about, for its own run', () => {
  const dir = project('waiting_fire_two_files');
  const alpha = lf(dir, 'run', 'alpha_main');
  const beta = lf(dir, 'run', 'beta_main');
  const idOf = (out: string) => /^run (\S+) /m.exec(out)?.[1] ?? assert.fail(out);
  const [alphaRun, betaRun] = [idOf(alpha.out), idOf(beta.out)];
  rewrite(dir, 'beta.mvt', (text) => text.replace('d: <text>', 'd: <number>').replace('fire Decide("osprey", go.Text)', 'fire Decide("osprey", 1)'));
  const { lines, waiting } = checked(dir);
  assert.equal(lines.length, 1, lines.join('\n'));
  assert.match(lines[0]!, /beta\.mvt:\d+:1 warning MOV_WAITING_FIRE 1 waiting run may fail at `fire Decide`: /);
  assert.deepEqual(waiting[0]!.runs, [betaRun]);
  assert.ok(waiting[0]!.file.endsWith('beta.mvt'), waiting[0]!.file);
  assert.ok(!lines[0]!.includes(alphaRun), lines[0]);
});
