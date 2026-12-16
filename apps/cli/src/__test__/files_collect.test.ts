// `listen-fire files collect` after a real `listen-fire run` stored a file through a module: the file is
// condemned on one collection and deleted on a later one (the test writes the time of the mark, so nothing
// sleeps), and it stays while a second run's saved values still mention it. Run against module-kit's
// filekeeper fixture, as module_files.test.ts is.

import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { DatabaseSync } from 'node:sqlite';

import { lf as lfSync, lfCommand } from './example';
import { lf, ok } from './interactive';

const FIXTURES = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures');
const FILEKEEPER = { name: '@lf/filekeeper', version: '0.0.0', lf: { component: 'filekeeper.wasm', reaches: [], capabilities: ['files'] } };
const HOUR = 60 * 60 * 1000;

const roots: string[] = [];
after(() => {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

let wasm: string | undefined;
function built(): string {
  wasm ??= execFileSync(process.execPath, [join(FIXTURES, 'filekeeper', 'build.mjs')], { encoding: 'utf8' }).trim();
  return wasm;
}

interface Project {
  dir: string;
  env: Record<string, string>;
}

async function setUp(): Promise<Project> {
  const root = mkdtempSync(join(tmpdir(), 'lf-files-collect-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'filekeeper'), { recursive: true });
  copyFileSync(built(), join(modules, 'filekeeper', 'filekeeper.wasm'));
  writeFileSync(join(modules, 'filekeeper', 'package.json'), JSON.stringify(FILEKEEPER));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  mkdirSync(join(dir, 'externals', 'filekeeper'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'filekeeper', 'lf-external.yaml'), 'name: filekeeper\ncomponent: "@lf/filekeeper"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const env = { LF_MODULES_DIR: modules };
  await ok(lf(dir, ['credential', 'add', '--module', 'filekeeper', 'k1'], { answers: ['secret-token'], env }));
  return { dir, env };
}

function program(fn: string, body: string): string {
  return `import { \`@lf/filekeeper\` as filekeeper } from adapters
import { k1 } from credentials

far = connect filekeeper using k1

function ${fn}(run: <manual-[:Invocations]->>) {
${body}
  return 1
}

listen to manual-[:Invocations]-> fire ${fn}
`;
}

function inProject({ dir, env }: Project, ...args: string[]): { code: number; out: string } {
  const run = spawnSync(...lfCommand(args), { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  return { code: run.status ?? -1, out: `${run.stdout}${run.stderr}` };
}

function stored(dir: string): string[] {
  try {
    return readdirSync(join(dir, '.lf/files/movement-files'), { withFileTypes: true, recursive: true })
      .filter((entry) => entry.isFile())
      .map((entry) => join(entry.parentPath, entry.name));
  } catch {
    return [];
  }
}

function inTheDatabase<T>(project: Project, work: (db: DatabaseSync) => T): T {
  const db = new DatabaseSync(join(project.dir, '.lf/state.db'));
  try {
    return work(db);
  } finally {
    db.close();
  }
}

/** A real run that stores one file through the module; its row is then aged by writing its time. */
function storedByARun(project: Project): { id: string } {
  writeFileSync(join(project.dir, 'movements', 'made.mvt'), program('made', '  write far-[:Notes]-> { Text: "put:hello there" }'));
  const ran = inProject(project, 'run', 'made');
  assert.equal(ran.code, 0, ran.out);
  assert.equal(stored(project.dir).length, 1, ran.out);
  const [row] = inTheDatabase(project, (db) => db.prepare("select file_id from stored_file where kind = 'stored'").all());
  assert.ok(row, 'the run recorded the file');
  inTheDatabase(project, (db) => db.prepare('update stored_file set stored_at = ?').run(Date.now() - 30 * HOUR));
  return { id: String(row.file_id) };
}

test('a file a run stored is condemned on one collection and deleted on a later one an hour after', async () => {
  const project = await setUp();
  const { id } = storedByARun(project);

  const dry = inProject(project, 'files', 'collect', '--dry-run');
  assert.equal(dry.code, 0, dry.out);
  assert.ok(dry.out.includes(`would be condemned ${id}`), dry.out);
  assert.equal(inTheDatabase(project, (db) => db.prepare('select condemned_at from stored_file').all())[0]?.condemned_at, null, 'a dry run writes no mark');

  const first = inProject(project, 'files', 'collect');
  assert.equal(first.code, 0, first.out);
  assert.ok(/1 condemned/.test(first.out) && /deleted 0 stored file/.test(first.out), first.out);
  assert.equal(stored(project.dir).length, 1, 'condemned, not deleted');

  const tooSoon = inProject(project, 'files', 'collect');
  assert.ok(/deleted 0 stored file/.test(tooSoon.out), tooSoon.out);
  assert.equal(stored(project.dir).length, 1, tooSoon.out);

  inTheDatabase(project, (db) => db.prepare('update stored_file set condemned_at = ?').run(Date.now() - 2 * HOUR));
  const listed = inProject(project, 'files', 'collect', '--dry-run');
  assert.ok(listed.out.includes(`would delete ${id}`), listed.out);
  const second = inProject(project, 'files', 'collect');
  assert.equal(second.code, 0, second.out);
  assert.ok(/deleted 1 stored file/.test(second.out), second.out);
  assert.deepEqual(stored(project.dir), []);
  assert.equal(inTheDatabase(project, (db) => db.prepare('select count(*) as n from stored_file').all())[0]?.n, 0);
});

test('the same file is kept while a second run\'s saved values mention it, and its mark is cleared', async () => {
  const project = await setUp();
  const { id } = storedByARun(project);
  assert.equal(inProject(project, 'files', 'collect').code, 0);
  inTheDatabase(project, (db) => db.prepare('update stored_file set condemned_at = ?').run(Date.now() - 2 * HOUR));
  writeFileSync(join(project.dir, 'movements', 'second.mvt'), program('second', '  write far-[:Notes]-> { Text: "plain" }'));
  const again = inProject(project, 'run', 'second', '--text', `see ${id}`);
  assert.equal(again.code, 0, again.out);
  const collected = inProject(project, 'files', 'collect');
  assert.equal(collected.code, 0, collected.out);
  assert.ok(/deleted 0 stored file/.test(collected.out), collected.out);
  assert.equal(stored(project.dir).length, 1, collected.out);
  assert.equal(inTheDatabase(project, (db) => db.prepare('select condemned_at from stored_file').all())[0]?.condemned_at, null);
});
