// The tenant a module is told, over a Postgres store, in every command: a `check`, a `catalog`, a `connect` family
// command (`credential add`) and a run for one team are told the same tenant, the store's. Two teams are told two.
// The commands that name no store (`credential add`, `modules show`) read the project's store slot, and so are told
// the team a run is told when it names no `--team`. Needs a Postgres (pg.ts) and psql.

import '../no_module_process';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { appendFileSync, copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync, lfCommand } from '../example';
import { freshTeam, POSTGRES_URL } from './pg';

const FILEKEEPER = resolve(__dirname, '../../../../../packages/module-kit/__test__/fixtures/filekeeper');
// The default team of a Postgres store, which a command naming no `--team` is for.
const DEFAULT_TEAM = '6c66206c-6f63-4061-8c00-000000000001';

const roots: string[] = [];
after(() => {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

interface Project {
  dir: string;
  env: Record<string, string>;
}

function setUp(options: { postgres: boolean }): Project {
  const wasm = execFileSync(process.execPath, [join(FILEKEEPER, 'build.mjs')], { encoding: 'utf8' }).trim();
  const root = mkdtempSync(join(tmpdir(), 'lf-tenant-pg-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'filekeeper'), { recursive: true });
  copyFileSync(wasm, join(modules, 'filekeeper', 'filekeeper.wasm'));
  writeFileSync(join(modules, 'filekeeper', 'package.json'), JSON.stringify({ name: '@lf/filekeeper', version: '0.0.0', lf: { component: 'filekeeper.wasm', reaches: [], capabilities: ['files'] } }));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  mkdirSync(join(dir, 'externals', 'filekeeper'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'filekeeper', 'lf-external.yaml'), 'name: filekeeper\ncomponent: "@lf/filekeeper"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  // The store slot names Postgres, so a command with no `--store` reads it as a run does.
  if (options.postgres) appendFileSync(join(dir, 'lf.yaml'), 'core:\n  store: "@builtin/postgres"\n');
  writeFileSync(
    join(dir, 'movements', 'noted.mvt'),
    `import { \`@lf/filekeeper\` as keeper } from adapters
import { k1 } from credentials

far = connect keeper using k1

function noted(run: <manual-[:Invocations]->>) {
  write far-[:Notes]-> { Text: "show:hello" }
  return 1
}

listen to manual-[:Invocations]-> fire noted
`,
  );
  const env: Record<string, string> = options.postgres ? { LF_MODULES_DIR: modules, LF_SECRET__STORE_POSTGRES__MODULE: 'store=@builtin/postgres', LF_SECRET__STORE_POSTGRES__URL: POSTGRES_URL } : { LF_MODULES_DIR: modules };
  return { dir, env };
}

function inProject({ dir, env }: Project, args: string[], answers: string[] = []): { code: number; out: string } {
  const run = spawnSync(...lfCommand(args), { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' }, input: answers.map((a) => `${a}\n`).join(''), encoding: 'utf8', timeout: 120_000 });
  return { code: run.status ?? -1, out: `${run.stdout}${run.stderr}` };
}

/** The tenants the module said it was told, one per call, in order. */
function told(out: string): string[] {
  const marker = 'filekeeper told=';
  return out.split('\n').flatMap((line) => {
    try {
      const message: unknown = Reflect.get(JSON.parse(line), 'message');
      return typeof message === 'string' && message.startsWith(marker) ? [message.slice(marker.length)] : [];
    } catch {
      return [];
    }
  });
}

function assertAll(out: string, tenant: string, what: string): void {
  const tenants = told(out);
  assert.ok(tenants.length > 0, `${what}: the module was told nothing\n${out}`);
  assert.deepEqual([...new Set(tenants)], [tenant], `${what}: ${JSON.stringify(tenants)}`);
}

test('check, catalog, credential add and a run tell a module the store\'s tenant, and two teams are told two', () => {
  const a = freshTeam();
  const b = freshTeam();
  const project = setUp({ postgres: true });
  try {
    const added = inProject(project, ['credential', 'add', '--module', 'filekeeper', 'k1'], ['secret-token']);
    assert.equal(added.code, 0, added.out);
    assertAll(added.out, DEFAULT_TEAM, 'credential add, no --team');
    const modules = inProject(project, ['modules', 'show', 'filekeeper']);
    assert.equal(modules.code, 0, modules.out);
    assertAll(modules.out, DEFAULT_TEAM, 'modules show, no --team');
    const unnamed = inProject(project, ['run', 'noted']);
    assert.equal(unnamed.code, 0, unnamed.out);
    assertAll(unnamed.out, DEFAULT_TEAM, 'a run with no --team');
    for (const { team } of [a, b]) {
      const on = ['--store', POSTGRES_URL, '--team', team];
      for (const command of [['check'], ['catalog'], ['run', 'noted']]) {
        const done = inProject(project, [...command, ...on]);
        assert.equal(done.code, 0, `${command[0]}: ${done.out}`);
        assertAll(done.out, team, `${command[0]} --team ${team}`);
      }
    }
  } finally {
    a.clear();
    b.clear();
  }
});

test('on SQLite every command tells a module `local`', () => {
  const project = setUp({ postgres: false });
  assert.equal(inProject(project, ['credential', 'add', '--module', 'filekeeper', 'k1'], ['secret-token']).code, 0);
  for (const command of [['check'], ['catalog'], ['run', 'noted']]) {
    const done = inProject(project, command);
    assert.equal(done.code, 0, `${command[0]}: ${done.out}`);
    assertAll(done.out, 'local', command[0] ?? '');
  }
});
