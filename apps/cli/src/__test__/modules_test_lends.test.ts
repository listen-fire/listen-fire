// `listen-fire modules test` on modules that declare `files` or `state`: the fixture module files-keeper
// (files_keeper_module/) passes against its fake with files lent; `lf.kit.files`, which the kit no longer reads, is
// refused by name like any unknown fact; a module that keeps state
// is lent it, with what `lf.kit.state` seeded; and the scratch folders the command makes are gone afterwards.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { spawn, spawnSync } from 'node:child_process';
import { copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync, lfCommand } from './example';
import { lf, ok } from './interactive';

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

async function tested(folder: string, more: Record<string, string> = {}): Promise<{ code: number; out: string }> {
  return lf(work, ['modules', 'test', folder], { env: { ...env, ...more } }).done;
}

test('files-keeper passes under modules test with files lent, and the command leaves no scratch folder', { timeout: 5 * 60_000 }, async () => {
  const dir = filesKeeperWith('keeper-files');
  const asked = join(work, 'asked.log');
  const { code, out } = await tested(dir, { FILES_KEEPER_ASKED: asked });
  assert.equal(code, 0, out);
  assert.match(out, /clean run {19}pass\n/);
  assert.match(out, /no failures\./);
  assert.deepEqual(readdirSync(scratch), [], 'the command left a folder in the temporary directory');
  // `fire_a_file` fires a run with a file argument; the clean run starts it with the others.
  const report: { passes: Array<{ programs: Array<{ program: string; ok: boolean }> }> } = JSON.parse(readFileSync(join(dir, 'kit-report.json'), 'utf8'));
  const clean = report.passes[0]?.programs ?? [];
  assert.deepEqual(clean.filter((program) => program.program === 'fire_a_file').map((program) => program.ok), [true], JSON.stringify(clean));
  // The fake was asked for the fired file's bytes, by the host: the module's `/notes` lists carry the link and `/served` is that file.
  const askedFor = readFileSync(asked, 'utf8').split('\n');
  assert.ok(askedFor.includes('GET /served'), `the fake was never asked for the fired file: ${askedFor.join(' | ')}`);
});

/** The proof `fire_a_file` in a project of its own, with the fake vendor started here: `modules test` makes no dry run, and the project it makes is gone afterwards. */
async function proofInAProject(): Promise<{ run: (...args: string[]) => string; asked: () => string[]; stop: () => void }> {
  const root = mkdtempSync(join(work, 'proof-'));
  const askedLog = join(root, 'asked.log');
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'files-keeper'), { recursive: true });
  copyFileSync(built(join(FILES_KEEPER, 'build.mjs')), join(modules, 'files-keeper', 'fileskeeper.wasm'));
  writeFileSync(join(modules, 'files-keeper', 'package.json'), JSON.stringify({ name: '@lf/files-keeper', version: '0.0.0', lf: { component: 'fileskeeper.wasm', reaches: [], capabilities: ['files'] } }));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  mkdirSync(join(dir, 'externals', 'files_keeper'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'files_keeper', 'lf-external.yaml'), 'name: files_keeper\ncomponent: "@lf/files-keeper"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const fake = spawn(process.execPath, [join(FILES_KEEPER, 'fake.cjs')], { env: { ...process.env, FILES_KEEPER_ASKED: askedLog } });
  const vendor = await new Promise<string>((found, failed) => {
    fake.stdout.on('data', (chunk: Buffer) => /listening (\S+)/.exec(chunk.toString()) && found(/listening (\S+)/.exec(chunk.toString())![1]!));
    fake.on('error', failed);
  });
  const projectEnv = { LF_MODULES_DIR: modules };
  try {
    await ok(lf(dir, ['connect', 'files_keeper', '--yes', '--base-url', vendor], { env: projectEnv }));
    await ok(lf(dir, ['credential', 'add', '--module', 'files_keeper', 'kit_test'], { answers: ['test-token'], env: projectEnv }));
  } catch (error) {
    fake.kill();
    throw error;
  }
  // The proof as the author wrote it: `modules test` runs the same text.
  const proof = readFileSync(join(FILES_KEEPER, 'kit-writes', 'fire_a_file.mvt'), 'utf8');
  writeFileSync(join(dir, 'movements', 'fire_a_file.mvt'), proof);
  return {
    run: (...args) => {
      const ran = spawnSync(...lfCommand(['run', 'fire_a_file', ...args]), { cwd: dir, env: { ...process.env, ...projectEnv, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
      assert.equal(ran.status, 0, `${ran.stdout}${ran.stderr}`);
      return `${ran.stdout}${ran.stderr}`;
    },
    asked: () => (existsSync(askedLog) ? readFileSync(askedLog, 'utf8').split('\n').filter(Boolean) : []),
    stop: () => void fake.kill(),
  };
}

test('the proof that fires a file asks the vendor for it in a real run, and asks nothing for it in a dry run', { timeout: 3 * 60_000 }, async () => {
  const project = await proofInAProject();
  try {
    project.run('--dry-run');
    assert.ok(!project.asked().includes('GET /served'), `a dry run asked the vendor for the file: ${project.asked().join(' | ')}`);
    assert.ok(project.asked().includes('GET /notes'), 'the dry run read the vendor, so the file was found');
    project.run();
    assert.equal(project.asked().filter((line) => line === 'GET /served').length, 1, project.asked().join(' | '));
  } finally {
    project.stop();
  }
});

test('lf.kit.files is refused by name like any fact the kit does not read, before any program runs', { timeout: 60_000 }, async () => {
  const dir = filesKeeperWith('keeper-files-fact', { files: { report: { path: 'fixtures/report.txt', contentType: 'text/plain' } } });
  const { code, out } = await tested(dir);
  assert.notEqual(code, 0, out);
  assert.match(out, /lf\.kit has "files", which the kit does not read/);
  assert.doesNotMatch(out, /clean run/);
  assert.deepEqual(readdirSync(scratch), []);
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
