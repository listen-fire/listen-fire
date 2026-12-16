// `listen-fire modules test` on modules that declare `files` or `state`: the fixture module files-keeper
// (files_keeper_module/) passes against its fake with files lent; `lf.kit.files` naming a file that is missing,
// outside the module or too large stops the command by name before any program runs; a module that keeps state
// is lent it, with what `lf.kit.state` seeded; and the scratch folders the command makes are gone afterwards.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf } from './interactive';

const FILES_KEEPER = resolve(__dirname, 'files_keeper_module');

const work = mkdtempSync(join(tmpdir(), 'lf-modules-test-lends-'));
const scratch = join(work, 'tmp');
mkdirSync(scratch);
const env = { LF_CACHE_DIR: join(work, 'cache'), TMPDIR: scratch };
after(() => rmSync(work, { recursive: true, force: true }));

function built(buildFile: string): string {
  return execFileSync(process.execPath, [buildFile], { encoding: 'utf8' }).trim();
}

/** A copy of the files-keeper fixture with `lf.kit` changed by `kit`, so the kit's report lands beside the copy. */
function filesKeeperWith(name: string, kit: Record<string, unknown> = {}): string {
  const dir = join(work, name);
  mkdirSync(dir);
  const manifest: { lf: { kit: Record<string, unknown> } } = JSON.parse(readFileSync(join(FILES_KEEPER, 'package.json'), 'utf8'));
  manifest.lf.kit = { ...manifest.lf.kit, ...kit };
  writeFileSync(join(dir, 'package.json'), JSON.stringify(manifest));
  copyFileSync(built(join(FILES_KEEPER, 'build.mjs')), join(dir, 'fileskeeper.wasm'));
  copyFileSync(join(FILES_KEEPER, 'fake.cjs'), join(dir, 'fake.cjs'));
  cpSync(join(FILES_KEEPER, 'kit-writes'), join(dir, 'kit-writes'), { recursive: true });
  return dir;
}

async function tested(folder: string): Promise<{ code: number; out: string }> {
  return lf(work, ['modules', 'test', folder], { env }).done;
}

test('files-keeper passes under modules test with files lent, and the command leaves no scratch folder', { timeout: 5 * 60_000 }, async () => {
  const dir = filesKeeperWith('keeper-files');
  const { code, out } = await tested(dir);
  assert.equal(code, 0, out);
  assert.match(out, /clean run {19}pass\n/);
  assert.match(out, /no failures\./);
  assert.deepEqual(readdirSync(scratch), [], 'the command left a folder in the temporary directory');
});

test('a fixture file that is missing fails by name before any program runs', { timeout: 60_000 }, async () => {
  const dir = filesKeeperWith('keeper-missing', { files: { report: { path: 'fixtures/report.txt', contentType: 'text/plain' } } });
  const { code, out } = await tested(dir);
  assert.notEqual(code, 0, out);
  assert.match(out, /lf\.kit\.files\.report\.path is "fixtures\/report\.txt", which is no file in the module's folder/);
  assert.doesNotMatch(out, /clean run/);
  assert.deepEqual(readdirSync(scratch), []);
});

test('a fixture file that leaves the module fails by name', { timeout: 60_000 }, async () => {
  const dir = filesKeeperWith('keeper-outside', { files: { report: { path: '../report.txt', contentType: 'text/plain' } } });
  const { code, out } = await tested(dir);
  assert.notEqual(code, 0, out);
  assert.match(out, /lf\.kit\.files\.report\.path is "\.\.\/report\.txt"; name a file inside the module's own folder/);
});

test('a fixture file that is there is accepted', { timeout: 5 * 60_000 }, async () => {
  const dir = filesKeeperWith('keeper-present', { files: { report: { path: 'fixtures/report.txt', contentType: 'text/plain' } } });
  mkdirSync(join(dir, 'fixtures'));
  writeFileSync(join(dir, 'fixtures', 'report.txt'), 'a fixture');
  const { code, out } = await tested(dir);
  assert.equal(code, 0, out);
});

const STATE_KEEPER = resolve(__dirname, 'state_keeper_module');

/** A copy of the state keeper fixture, seeded with `state` through `lf.kit.state`. */
function stateKeeperWith(name: string, state: Record<string, unknown>): string {
  const dir = join(work, name);
  mkdirSync(dir);
  const manifest: { lf: { kit: Record<string, unknown> } } = JSON.parse(readFileSync(join(STATE_KEEPER, 'package.json'), 'utf8'));
  manifest.lf.kit = { ...manifest.lf.kit, state };
  writeFileSync(join(dir, 'package.json'), JSON.stringify(manifest));
  copyFileSync(built(join(STATE_KEEPER, 'build.mjs')), join(dir, 'statekeeper.wasm'));
  copyFileSync(join(STATE_KEEPER, 'fake.cjs'), join(dir, 'fake.cjs'));
  cpSync(join(STATE_KEEPER, 'kit-calls'), join(dir, 'kit-calls'), { recursive: true });
  return dir;
}

test('a module that keeps state is lent it under modules test, with what lf.kit.state seeded', { timeout: 5 * 60_000 }, async () => {
  const { code, out } = await tested(stateKeeperWith('state-seeded', { seeded: 'from lf.kit.state' }));
  assert.equal(code, 0, out);
  assert.match(out, /clean run {19}pass\n/);
  assert.deepEqual(readdirSync(scratch), []);
});

test('state written in one call is read in a later call of the program, and is absent from the next program', { timeout: 5 * 60_000 }, async () => {
  const dir = stateKeeperWith('state-written', { seeded: 'from lf.kit.state' });
  const { code, out } = await tested(dir);
  assert.equal(code, 0, out);
  // The program that expects nothing must run after the one that writes, or it would pass for no reason.
  const report: { passes: { pass: string; programs: { program: string; ok: boolean | null }[] }[] } = JSON.parse(readFileSync(join(dir, 'kit-report.json'), 'utf8'));
  const clean = report.passes.find((pass) => pass.pass === 'clean');
  assert.deepEqual(clean?.programs.map((p) => [p.program, p.ok]), [['remember', true], ['remembers_nothing', true]]);
});

test('the same module with nothing seeded reads nothing, so the test above proves the seed arrived', { timeout: 5 * 60_000 }, async () => {
  const { code, out } = await tested(stateKeeperWith('state-unseeded', {}));
  assert.notEqual(code, 0, out);
  assert.match(out, /the module read nothing was seeded/);
});
