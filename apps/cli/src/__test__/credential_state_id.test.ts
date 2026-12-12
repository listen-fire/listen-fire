// A credential of a module that keeps state gets a random id of its own (the
// `lf_state_id` field of its entry) when it is added, and keeps it through an
// update that signs nobody in again. Run against module-kit's keeper fixture.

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
const ID = /^[0-9a-f-]{36}$/;

function setUp(): { dir: string; env: Record<string, string> } {
  const root = mkdtempSync(join(tmpdir(), 'lf-credential-state-id-'));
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
  return { dir, env: { LF_MODULES_DIR: modules } };
}

function entries(dir: string): Record<string, Record<string, string>> {
  const text = readFileSync(join(dir, '.lf/secrets.yaml'), 'utf8');
  const parsed: Record<string, Record<string, string>> = {};
  let current: Record<string, string> | undefined;
  for (const line of text.split('\n')) {
    const head = /^([A-Za-z0-9_]+):\s*$/.exec(line);
    const field = /^\s+([A-Za-z0-9_]+):\s*(.*)$/.exec(line);
    if (head !== null) parsed[head[1]] = current = {};
    else if (field !== null && current !== undefined) current[field[1]] = field[2].replace(/^"|"$/g, '');
  }
  return parsed;
}

async function add(dir: string, env: Record<string, string>, name: string): Promise<void> {
  await ok(lf(dir, ['credential', 'add', '--module', 'keeper', name], { answers: ['secret-token'], env }));
}

test('each credential added gets an id of its own, and an update that signs nobody in keeps it', async () => {
  const { dir, env } = setUp();
  await add(dir, env, 'k1');
  await add(dir, env, 'k2');
  const added = entries(dir);
  assert.match(added.k1.lf_state_id, ID);
  assert.match(added.k2.lf_state_id, ID);
  assert.notEqual(added.k1.lf_state_id, added.k2.lf_state_id);

  await ok(lf(dir, ['credential', 'update', 'k1', '--no-reauthorize'], { answers: [''], env }));
  assert.equal(entries(dir).k1.lf_state_id, added.k1.lf_state_id);
});

test('an entry written by hand with no id gets one when it is updated', async () => {
  const { dir, env } = setUp();
  writeFileSync(join(dir, '.lf/secrets.yaml'), 'by_hand:\n  module: keeper\n  credential: token\n  token: secret-token\n', { mode: 0o600 });
  assert.equal(entries(dir).by_hand.lf_state_id, undefined);
  await ok(lf(dir, ['credential', 'update', 'by_hand', '--no-reauthorize'], { answers: [''], env }));
  assert.match(entries(dir).by_hand.lf_state_id, ID);
});

test('credential list shows no field values, the state id included', async () => {
  const { dir, env } = setUp();
  await add(dir, env, 'k1');
  const id = entries(dir).k1.lf_state_id;
  const listed = spawnSync(...lfCommand(['credential', 'list', '--json']), { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  const out = `${listed.stdout}${listed.stderr}`;
  assert.equal(listed.status, 0, out);
  assert.ok(out.includes('k1'), out);
  assert.ok(!out.includes(id) && !out.includes('secret-token'), out);
});
