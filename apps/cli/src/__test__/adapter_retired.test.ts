// `listen-fire check` on a program that names an adapter a module says it replaced: the shelf fixture (shelf_module/)
// declares `replaces: ['bookcase']` in its manifest, the catalog carries it, and the checker names the shelf instead.
// `check` reads only the modules some file imports, so the project has a program that imports the shelf.

import './no_module_process';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync, lfCommand } from './example';
import { lf, ok } from './interactive';

const SHELF = resolve(__dirname, 'shelf_module');

const work = mkdtempSync(join(tmpdir(), 'lf-adapter-retired-'));
after(() => rmSync(work, { recursive: true, force: true }));

const RETIRED = 'error MOV_ADAPTER_RETIRED `bookcase` is now part of `shelf`: change the import and the connect to `shelf`, and add the credential again with `listen-fire credential add --module @lf/shelf`';

test('check names the module that replaced an adapter a program still imports and connects', async () => {
  const modules = join(work, 'modules');
  mkdirSync(join(modules, 'shelf'), { recursive: true });
  copyFileSync(execFileSync(process.execPath, [join(SHELF, 'build.mjs')], { encoding: 'utf8' }).trim(), join(modules, 'shelf', 'shelf.wasm'));
  writeFileSync(join(modules, 'shelf', 'package.json'), JSON.stringify({ name: '@lf/shelf', version: '0.0.0', lf: { component: 'shelf.wasm', reaches: [], capabilities: ['state'] } }));
  assert.equal(lfSync(work, 'init', 'proj').code, 0);
  const dir = join(work, 'proj');
  mkdirSync(join(dir, 'externals', 'shelf'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'shelf', 'lf-external.yaml'), 'name: shelf\ncomponent: "@lf/shelf"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const env = { LF_MODULES_DIR: modules };
  await ok(lf(dir, ['credential', 'add', '--module', 'shelf', 's1'], { answers: ['secret-token'], env }));
  // `check` starts only the modules the files import, so one program names the shelf: then the catalog holds its `replaces`.
  writeFileSync(join(dir, 'movements', 'shelved.mvt'), 'import { `@lf/shelf` as shelf } from adapters\nimport { s1 } from credentials\n\ns = connect shelf using s1\n\nfunction shelved(run: <manual-[:Invocations]->>) {\n  return 1\n}\n\nlisten to manual-[:Invocations]-> fire shelved\n');
  writeFileSync(join(dir, 'movements', 'old.mvt'), 'import { bookcase } from adapters\n\nfunction old(run: <manual-[:Invocations]->>) {\n  return 1\n}\n\nlisten to manual-[:Invocations]-> fire old\n');
  writeFileSync(join(dir, 'movements', 'old_connect.mvt'), 'import { s1 } from credentials\n\nb = connect bookcase using s1\n\nfunction old_connect(run: <manual-[:Invocations]->>) {\n  return 1\n}\n\nlisten to manual-[:Invocations]-> fire old_connect\n');
  const checked = spawnSync(...lfCommand(['check']), { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  const out = `${checked.stdout}${checked.stderr}`;
  assert.equal(checked.status, 1, out);
  const lines = out.split('\n').filter((line) => line.includes('MOV_ADAPTER_RETIRED'));
  assert.equal(lines.length, 2, out);
  assert.ok(lines.some((line) => line.includes('/movements/old.mvt:') && line.endsWith(RETIRED)), out);
  assert.ok(lines.some((line) => line.includes('/movements/old_connect.mvt:') && line.endsWith(RETIRED)), out);
});
