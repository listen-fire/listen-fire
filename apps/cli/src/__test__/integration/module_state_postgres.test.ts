// Module state over a Postgres store: two runs through one credential read the
// keeper fixture's counter on, and the rows are the team's in lf.module_state.
// Needs a Postgres (pg.ts) and psql.

import '../no_module_process';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf as lfSync, lfCommand } from '../example';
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

listen to manual-[:Invocations]-> fire look
listen to manual-[:Invocations]-> fire note
`;

test('state kept through a Postgres store is the team\'s rows, and the second run reads on from the first', async () => {
  const { team, clear } = freshTeam();
  const root = mkdtempSync(join(tmpdir(), 'lf-module-state-pg-'));
  try {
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
    await ok(lf(dir, ['credential', 'add', '--module', 'keeper', 'k1'], { answers: ['secret-token'], env: { LF_MODULES_DIR: modules } }));
    writeFileSync(join(dir, 'movements', 'main.mvt'), PROGRAMS);

    const run = (fn: string): string => {
      const ran = spawnSync(...lfCommand(['run', fn, '--json', '--store', POSTGRES_URL, '--team', team]), { cwd: dir, encoding: 'utf8', env: { ...process.env, LF_MODULES_DIR: modules, NODE_NO_WARNINGS: '1' } });
      assert.equal(ran.status, 0, `${ran.stdout}${ran.stderr}`);
      const doc = JSON.parse(ran.stdout.split('\n').find((line) => line.startsWith('{"ok"')) ?? 'null') as { runs: Array<{ returned: { value: unknown } | null }> };
      const value = doc.runs[0]?.returned?.value;
      return Array.isArray(value) ? String(value[value.length - 1]) : '';
    };

    assert.equal(run('look'), 'reads=1');
    run('note');
    assert.equal(run('look'), 'reads=2');

    assert.deepEqual(psql(`select key from lf.module_state where team_id = '${team}' order by key`), [['note/1'], ['reads']]);
    assert.deepEqual(psql(`select keys from lf.module_state_usage where team_id = '${team}'`), [['2']]);
  } finally {
    clear();
    rmSync(root, { recursive: true, force: true });
  }
});
