// What the operator sees and does with module state: `modules state list` and
// `modules state delete`, and the state `credential delete` takes with it.
// Run against module-kit's keeper fixture, which counts its reads in `reads`.

import './no_module_process';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf as lfSync, lfCommand } from './example';
import { lf, ok } from './interactive';

const KEEPER_FIXTURE = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures/keeper');
const PACKAGE = { name: '@lf/keeper', version: '0.0.0', lf: { component: 'keeper.wasm', reaches: [], capabilities: ['state'] } };

function program(name: string): string {
  return `import { \`@lf/keeper\` as keeper } from adapters
import { ${name} } from credentials

far = connect keeper using ${name}

function look_${name}(run: <manual-[:Invocations]->>) {
  l1 = far-[r2:Notes]-> {
    return r2
  }
  return count(l1)
}

listen to manual-[:Invocations]-> fire look_${name}
`;
}

async function setUp(): Promise<{ dir: string; env: Record<string, string> }> {
  const root = mkdtempSync(join(tmpdir(), 'lf-module-state-commands-'));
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
  for (const name of ['k1', 'k2']) {
    await ok(lf(dir, ['credential', 'add', '--module', 'keeper', name], { answers: ['secret-token'], env }));
    writeFileSync(join(dir, 'movements', `look_${name}.mvt`), program(name));
  }
  return { dir, env };
}

function inProject(dir: string, env: Record<string, string>, ...args: string[]): { code: number; out: string } {
  const run = spawnSync(...lfCommand(args), { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  return { code: run.status ?? -1, out: `${run.stdout}${run.stderr}` };
}

function stateIdOf(dir: string, name: string): string {
  const text = readFileSync(join(dir, '.lf/secrets.yaml'), 'utf8');
  const entry = new RegExp(`^${name}:\\n((?:[ ]+.*\\n)*)`, 'm').exec(text);
  const id = entry === null ? null : /lf_state_id:\s*"?([0-9a-f-]{36})/.exec(entry[1]);
  assert.ok(id !== null, text);
  return id[1];
}

function withoutEntry(dir: string, name: string): void {
  const path = join(dir, '.lf/secrets.yaml');
  writeFileSync(path, readFileSync(path, 'utf8').replace(new RegExp(`^${name}:\\n(?:[ ]+.*\\n)*`, 'm'), ''), { mode: 0o600 });
}

function ranThrough(dir: string, env: Record<string, string>, name: string): void {
  const ran = inProject(dir, env, 'run', `look_${name}`);
  assert.equal(ran.code, 0, ran.out);
}

test('state lists by credential, shows its keys, and is deleted by id', async () => {
  const { dir, env } = await setUp();
  const empty = inProject(dir, env, 'modules', 'state', 'list');
  assert.equal(empty.code, 0, empty.out);
  assert.match(empty.out, /no module state is kept here/);

  ranThrough(dir, env, 'k1');
  const id = stateIdOf(dir, 'k1');
  const listed = inProject(dir, env, 'modules', 'state', 'list');
  assert.equal(listed.code, 0, listed.out);
  const lines = listed.out.trim().split('\n');
  assert.equal(lines.length, 1, listed.out);
  assert.match(lines[0], new RegExp(`^${id}  @lf/keeper  k1  1 keys, \\d+ bytes$`));

  const asJson = JSON.parse(inProject(dir, env, 'modules', 'state', 'list', '--json').out) as { states: Array<Record<string, unknown>> };
  assert.equal(asJson.states.length, 1);
  assert.equal(asJson.states[0].stateId, id);
  assert.equal(asJson.states[0].credential, 'k1');
  assert.equal(asJson.states[0].keys, 1);

  const keys = inProject(dir, env, 'modules', 'state', 'list', 'k1');
  assert.equal(keys.code, 0, keys.out);
  assert.match(keys.out.trim(), /^@lf\/keeper {2}reads {2}1$/);
  assert.equal(inProject(dir, env, 'modules', 'state', 'list', id).out, keys.out);
  const keysJson = JSON.parse(inProject(dir, env, 'modules', 'state', 'list', 'k1', '--json').out) as { entries: unknown[] };
  assert.deepEqual(keysJson.entries, [{ module: '@lf/keeper', key: 'reads', value: 1 }]);
  assert.ok(!`${listed.out}${keys.out}`.includes('secret-token'));

  withoutEntry(dir, 'k1');
  const orphaned = inProject(dir, env, 'modules', 'state', 'list');
  assert.match(orphaned.out, /no credential reaches it/);
  const deleted = inProject(dir, env, 'modules', 'state', 'delete', id);
  assert.equal(deleted.code, 0, deleted.out);
  assert.match(deleted.out, new RegExp(`^deleted the module state ${id} \\(1 keys\\)$`, 'm'));
  assert.match(inProject(dir, env, 'modules', 'state', 'list').out, /no module state is kept here/);
});

test('credential delete deletes the state the credential kept', async () => {
  const { dir, env } = await setUp();
  ranThrough(dir, env, 'k1');
  ranThrough(dir, env, 'k2');
  assert.equal(inProject(dir, env, 'modules', 'state', 'list').out.trim().split('\n').length, 2);
  const k2 = stateIdOf(dir, 'k2');

  const removed = inProject(dir, env, 'credential', 'delete', 'k2');
  assert.equal(removed.code, 0, removed.out);
  const left = inProject(dir, env, 'modules', 'state', 'list');
  assert.ok(!left.out.includes(k2) && left.out.includes(stateIdOf(dir, 'k1')), left.out);
});
