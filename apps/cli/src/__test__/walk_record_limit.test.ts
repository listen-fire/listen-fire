// A walk's kept records count against the engine's list limit
// (MOVEMENT_MAX_COLLECTION_ITEMS) while it fetches. The fake module
// (walk_record_module) answers five records to a walk of its `Deals`.

import './no_module_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lfCommand, project } from './example';

const PROGRAM = `deals = connect #deals

function go(run: <manual-[:Invocations]->>) {
  ids = deals-[d:Deals]-> {
    return d.Id
  }
  fail("read the deals")
}

listen to manual-[:Invocations]-> fire go
`;

function walking(): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/deals');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'walk_record_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: deals\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/go.mvt'), PROGRAM);
  return dir;
}

function run(dir: string, limit: string | undefined): { code: number | null; out: string } {
  const env: NodeJS.ProcessEnv = { ...process.env, NODE_NO_WARNINGS: '1' };
  if (limit === undefined) delete env.MOVEMENT_MAX_COLLECTION_ITEMS;
  else env.MOVEMENT_MAX_COLLECTION_ITEMS = limit;
  const result = spawnSync(...lfCommand(['run', 'go']), { cwd: dir, encoding: 'utf8', env });
  return { code: result.status, out: `${result.stdout}${result.stderr}` };
}

test('a walk that keeps more than MOVEMENT_MAX_COLLECTION_ITEMS fails naming the walk', () => {
  const { code, out } = run(walking(), '3');
  assert.equal(code, 1, out);
  assert.ok(
    out.includes(
      "the walk over 'Deals' kept more than 3 records, the most one list may hold (MOVEMENT_MAX_COLLECTION_ITEMS). Add a LIMIT or a narrower WHERE.",
    ),
    out,
  );
  assert.ok(!out.includes('read the deals'), out);
});

test('a walk within the limit reaches the program', () => {
  const { code, out } = run(walking(), '5');
  assert.equal(code, 1, out);
  assert.ok(out.includes('read the deals'), out);
});

test('a limit that is not a positive whole number refuses the run', () => {
  for (const value of ['0', '-1', 'lots']) {
    const { code, out } = run(walking(), value);
    assert.equal(code, 1, `${value}: ${out}`);
    assert.ok(out.includes('MOVEMENT_MAX_COLLECTION_ITEMS'), `${value}: ${out}`);
    assert.ok(!out.includes('read the deals'), `${value}: ${out}`);
  }
});
