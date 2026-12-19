// A page that says `more` is a walk the module cut at its own ceiling: with no
// LIMIT, a LIMIT the walk did not reach, or an ORDER BY the engine applies,
// the run fails naming the walk. The fake module (ceiling_module) answers
// three records and `more`.

import './no_module_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lfCommand, project } from './example';

function program(clause: string, walk: 'block' | 'expression'): string {
  const read = walk === 'block' ? `deals-[d:Deals${clause}]-> {\n    return d.Id\n  }` : `deals-[d:Deals${clause}]->.Id`;
  return `deals = connect #deals

function go(run: <manual-[:Invocations]->>) {
  ids = ${read}
  fail("read the deals")
}

listen to manual-[:Invocations]-> fire go
`;
}

function run(clause: string, command = 'run', walk: 'block' | 'expression' = 'block'): { code: number | null; out: string } {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/deals');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'ceiling_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: deals\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/go.mvt'), program(clause, walk));
  const result = spawnSync(...lfCommand(command === 'check' ? ['check'] : [command, 'go']), { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1' } });
  return { code: result.status, out: `${result.stdout}${result.stderr}` };
}

test('a walk the module cut, with no LIMIT, fails with MOVENG_WALK_CUT naming the walk', () => {
  const { code, out } = run('');
  assert.equal(code, 1, out);
  assert.ok(out.includes('MOVENG_WALK_CUT'), out);
  assert.ok(out.includes("The walk over 'Deals' stopped at"), out);
  assert.ok(!out.includes('read the deals'), out);
});

test('a LIMIT the walk reached before the cut passes', () => {
  const { code, out } = run(' ORDER BY d.N LIMIT 2');
  assert.equal(code, 1, out);
  assert.ok(out.includes('read the deals'), out);
});

// ceiling_module pages in `N` order: the engine sorts by `d.Id`, so the top
// two of the three records before the cut need not be the walk's.
test('a LIMIT reached before the cut fails when the engine, not the module, sorts the walk', () => {
  const { code, out } = run(' ORDER BY d.Id LIMIT 2');
  assert.equal(code, 1, out);
  assert.ok(out.includes('MOVENG_WALK_CUT'), out);
  assert.ok(out.includes("The module cut the list before the engine could sort it by the walk's ORDER BY"), out);
  assert.ok(!out.includes('read the deals'), out);
});

test('a LIMIT the walk did not reach fails with MOVENG_WALK_CUT', () => {
  const { code, out } = run(' ORDER BY d.Id LIMIT 5');
  assert.equal(code, 1, out);
  assert.ok(out.includes('MOVENG_WALK_CUT'), out);
});

test('a walk inside an expression the module cut fails with MOVENG_WALK_CUT, and passes with a LIMIT it reached', () => {
  const cut = run('', 'run', 'expression');
  assert.equal(cut.code, 1, cut.out);
  assert.ok(cut.out.includes('MOVENG_WALK_CUT'), cut.out);
  assert.ok(!cut.out.includes('read the deals'), cut.out);
  const limited = run(' ORDER BY d.N LIMIT 2', 'run', 'expression');
  assert.equal(limited.code, 1, limited.out);
  assert.ok(limited.out.includes('read the deals'), limited.out);
});

test('listen-fire check warns a walk with no LIMIT over the module\'s ceiling, and not one within it', () => {
  const unlimited = run('', 'check');
  assert.ok(unlimited.out.includes('MOV_WALK_CEILING'), unlimited.out);
  assert.ok(unlimited.out.includes("Every run reads at most 3 records of 'Deals', the module's own ceiling"), unlimited.out);
  const limited = run(' ORDER BY d.N LIMIT 2', 'check');
  assert.ok(!limited.out.includes('MOV_WALK_CEILING'), limited.out);
});
