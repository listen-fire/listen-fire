// Module state over a Postgres store: two runs through one credential read the
// keeper fixture's counter on and the rows are the team's in lf.module_state;
// `check` on Postgres reads state and cannot write it; deleting a credential deletes its
// state in the database the project names, and succeeds quietly against one that has no
// module state tables.
// Needs a Postgres (pg.ts) and psql.

import '../no_module_process';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { appendFileSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf as lfSync, lfCommand } from '../example';
import { lfBinary } from '../lf_bin';
import { lf, ok } from '../interactive';
import { freshTeam, POSTGRES_URL, psql } from './pg';

const KEEPER_FIXTURE = resolve(__dirname, '../../../../../packages/module-kit/__test__/fixtures/keeper');
const PACKAGE = { name: '@lf/keeper', version: '0.0.0', lf: { component: 'keeper.wasm', reaches: [], capabilities: ['state'] } };

const PROGRAMS = `import { \`@lf/keeper\` as keeper } from adapters
import { k1 } from credentials

far = connect keeper using k1

function look(run: <manual-[:Invocations]->>) {
  l1 = far-[r2:Notes]-> {
    return r2.Text
  }
  return l1
}

function note(run: <manual-[:Invocations]->>) {
  write far-[:Notes]-> { Text: "kept" }
  return 1
}

function seed(run: <manual-[:Invocations]->>) {
  write far-[:Notes]-> { Text: "seen:hello" }
  return 1
}

listen to manual-[:Invocations]-> fire look
listen to manual-[:Invocations]-> fire note
listen to manual-[:Invocations]-> fire seed
`;

interface Kept {
  root: string;
  dir: string;
  env: Record<string, string>;
}

/** A project with the keeper installed and one credential, `k1`, added before any store is named. */
async function keptProject(): Promise<Kept> {
  const root = mkdtempSync(join(tmpdir(), 'lf-module-state-pg-'));
  const modules = join(root, 'modules');
  const wasm = execFileSync(process.execPath, [join(KEEPER_FIXTURE, 'build.mjs')], { encoding: 'utf8' }).trim();
  mkdirSync(join(modules, 'keeper'), { recursive: true });
  copyFileSync(wasm, join(modules, 'keeper', 'keeper.wasm'));
  writeFileSync(join(modules, 'keeper', 'package.json'), JSON.stringify(PACKAGE));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  mkdirSync(join(dir, 'externals', 'keeper'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'keeper', 'lf-external.yaml'), 'name: keeper\ncomponent: "@lf/keeper"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const env = { LF_MODULES_DIR: modules };
  await ok(lf(dir, ['credential', 'add', '--module', 'keeper', 'k1'], { answers: ['secret-token'], env }));
  writeFileSync(join(dir, 'movements', 'main.mvt'), PROGRAMS);
  return { root, dir, env };
}

function inProject(project: Kept, args: string[]): { code: number; out: string } {
  const ran = spawnSync(...lfCommand(args), { cwd: project.dir, encoding: 'utf8', env: { ...process.env, ...project.env, NODE_NO_WARNINGS: '1' } });
  return { code: ran.status ?? -1, out: `${ran.stdout}${ran.stderr}` };
}

function onPostgres(team: string): string[] {
  return ['--store', POSTGRES_URL, '--team', team];
}

function valueOf(out: string): string {
  const line = out.split('\n').find((text) => text.startsWith('{"ok"'));
  assert.ok(line !== undefined, `run printed no JSON document:\n${out}`);
  const doc: unknown = JSON.parse(line);
  const first = isRecord(doc) && Array.isArray(doc.runs) ? doc.runs[0] : undefined;
  const value = isRecord(first) && isRecord(first.returned) ? first.returned.value : undefined;
  return Array.isArray(value) ? String(value[value.length - 1]) : '';
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

test('state kept through a Postgres store is the team\'s rows, and the second run reads on from the first', async () => {
  const { team, clear } = freshTeam();
  const project = await keptProject();
  try {
    const run = (fn: string): string => {
      const ran = inProject(project, ['run', fn, '--json', ...onPostgres(team)]);
      assert.equal(ran.code, 0, ran.out);
      return valueOf(ran.out);
    };

    assert.equal(run('look'), 'reads=1');
    run('note');
    assert.equal(run('look'), 'reads=2');

    assert.deepEqual(psql(`select key from lf.module_state where team_id = '${team}' order by key`), [['note/1'], ['reads']]);
    assert.deepEqual(psql(`select keys from lf.module_state_usage where team_id = '${team}'`), [['2']]);
  } finally {
    clear();
    rmSync(project.root, { recursive: true, force: true });
  }
});

test('check on Postgres reads the state and cannot write it', async () => {
  const { team, clear } = freshTeam();
  const project = await keptProject();
  try {
    const seeded = inProject(project, ['run', 'seed', '--json', ...onPostgres(team)]);
    assert.equal(seeded.code, 0, seeded.out);
    const checked = inProject(project, ['check', ...onPostgres(team)]);
    assert.equal(checked.code, 0, checked.out);
    assert.ok(checked.out.includes('keeper listEntryPoints read=\\"hello\\" write='), checked.out);
    assert.ok(checked.out.includes('write=module state is read only in a \\"listEntryPoints\\" call'), checked.out);
    assert.deepEqual(psql(`select key from lf.module_state where team_id = '${team}' order by key`), [['seen']]);
  } finally {
    clear();
    rmSync(project.root, { recursive: true, force: true });
  }
});

/** A throwaway database the project names as its store in its settings; dropped afterwards. */
async function inThrowawayDatabase(project: Kept, body: (url: URL) => void): Promise<void> {
  const database = `lf_state_${randomUUID().replaceAll('-', '')}`;
  const url = new URL(POSTGRES_URL);
  url.pathname = `/${database}`;
  psql(`create database ${database}`);
  try {
    appendFileSync(join(project.dir, 'lf.yaml'), 'core:\n  store: "@builtin/postgres"\n');
    appendFileSync(join(project.dir, '.lf/secrets.yaml'), `store_postgres:\n  module: store=@builtin/postgres\n  url: ${url.href}\n`);
    body(url);
  } finally {
    psql(`drop database if exists ${database}`);
    rmSync(project.root, { recursive: true, force: true });
  }
}

function inDatabase(url: URL, query: string): string {
  const ran = spawnSync('psql', [url.href, '-X', '-q', '-A', '-t', '-c', query], { encoding: 'utf8' });
  assert.equal(ran.status, 0, ran.stderr);
  return ran.stdout.trim();
}

test('deleting a credential succeeds quietly against a Postgres database with no module state tables', async () => {
  const project = await keptProject();
  // An entry the tool never migrated a schema for: the database has no `lf` schema at all.
  await inThrowawayDatabase(project, (url) => {
    const deleted = inProject(project, ['credential', 'delete', 'k1']);
    assert.equal(deleted.code, 0, deleted.out);
    assert.ok(!deleted.out.includes('could not be deleted'), deleted.out);
    assert.equal(inDatabase(url, "select count(*) from pg_namespace where nspname = 'lf'"), '0', 'the delete created nothing in the database');
  });
});

test('deleting a credential deletes its state from the Postgres database the project names, and not from the SQLite file', async () => {
  const project = await keptProject();
  await inThrowawayDatabase(project, (url) => {
    // The setup the contract bridge runs before it listens creates and migrates the schema.
    const setup = spawnSync(lfBinary(), ['--contract-store', url.href, '--listen', '0'], { encoding: 'utf8', timeout: 15_000 });
    assert.ok(setup.stdout.includes('listening '), setup.stderr);
    const ran = inProject(project, ['run', 'note', '--json']);
    assert.equal(ran.code, 0, ran.out);
    assert.notEqual(inDatabase(url, 'select count(*) from lf.module_state'), '0', 'the run kept its state in the named database');
    assert.equal(existsSync(join(project.dir, '.lf', 'state.db')), false, 'nothing was kept in a SQLite file');
    const deleted = inProject(project, ['credential', 'delete', 'k1']);
    assert.equal(deleted.code, 0, deleted.out);
    assert.equal(inDatabase(url, 'select count(*) from lf.module_state'), '0');
    assert.equal(inDatabase(url, 'select count(*) from lf.module_state_usage'), '0');
  });
});
