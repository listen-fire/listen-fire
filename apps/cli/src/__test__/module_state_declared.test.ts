// A module says in its package whether it keeps state (`lf.capabilities`), and
// the component it ships must import exactly what the package says. Run against
// module-kit's keeper fixture (a component that imports the handle) and its
// reacher fixture (one that does not), each installed as a built-in module of a
// modules folder of its own.

import './no_module_process';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf, lfCommand } from './example';

const FIXTURES = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures');

function built(fixture: string): string {
  return execFileSync(process.execPath, [join(FIXTURES, fixture, 'build.mjs')], { encoding: 'utf8' }).trim();
}

function install(modules: string, fixture: { name: string; wasm: string; package: Record<string, unknown> }): void {
  mkdirSync(join(modules, fixture.name), { recursive: true });
  copyFileSync(fixture.wasm, join(modules, fixture.name, `${fixture.name}.wasm`));
  writeFileSync(join(modules, fixture.name, 'package.json'), JSON.stringify(fixture.package));
}

const KEEPER = { name: '@lf/keeper', version: '0.0.0', lf: { component: 'keeper.wasm', reaches: [], capabilities: ['state'] } };
const REACHER = { name: '@listen-fire/reacher-fixture', version: '0.0.0', lf: { component: 'reacher.wasm', reaches: ['reacher.example'] } };

/** A project whose externals `keeper` and `reacher` name the fixtures installed in `modules`, and whose program connects `uses`. */
function projectOver(root: string, uses: 'keeper' | 'reacher'): string {
  assert.equal(lf(root, 'init', 'declaring').code, 0);
  const dir = join(root, 'declaring');
  for (const [external, component] of [['keeper', '@lf/keeper'], ['reacher', '@lf/reacher']]) {
    mkdirSync(join(dir, 'externals', external), { recursive: true });
    writeFileSync(join(dir, 'externals', external, 'lf-external.yaml'), `name: ${external}\ncomponent: "${component}"\n`);
  }
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), 'my_keeper:\n  external: keeper\n  token: t\nmy_reacher:\n  external: reacher\n', { mode: 0o600 });
  writeFileSync(
    join(dir, 'movements/main.mvt'),
    `import { \`@lf/${uses}\` as ${uses} } from adapters
import { my_${uses} } from credentials

far = connect ${uses} using my_${uses}

function look(run: <manual-[:Invocations]->>) {
  return 1
}

listen to manual-[:Invocations]-> fire look
`,
  );
  return dir;
}

function setUp(options: { keeper: Record<string, unknown>; uses: 'keeper' | 'reacher' }): { dir: string; env: NodeJS.ProcessEnv } {
  const root = mkdtempSync(join(tmpdir(), 'lf-module-state-declared-'));
  const modules = join(root, 'modules');
  install(modules, { name: 'keeper', wasm: built('keeper'), package: options.keeper });
  install(modules, { name: 'reacher', wasm: built('reacher'), package: REACHER });
  return { dir: projectOver(root, options.uses), env: { ...process.env, LF_MODULES_DIR: modules, NODE_NO_WARNINGS: '1' } };
}

function inProject(dir: string, env: NodeJS.ProcessEnv, ...args: string[]): { code: number; out: string } {
  const run = spawnSync(...lfCommand(args), { cwd: dir, env, encoding: 'utf8' });
  return { code: run.status ?? -1, out: `${run.stdout}${run.stderr}` };
}

test('modules show says whether a module keeps state', () => {
  const { dir, env } = setUp({ keeper: KEEPER, uses: 'keeper' });
  const keeper = JSON.parse(inProject(dir, env, 'modules', 'show', 'keeper', '--json').out) as { keepsState?: unknown };
  assert.equal(keeper.keepsState, true);
  const reacher = JSON.parse(inProject(dir, env, 'modules', 'show', 'reacher', '--json').out) as { keepsState?: unknown };
  assert.equal(reacher.keepsState, false);
  const text = inProject(dir, env, 'modules', 'show', 'keeper').out;
  assert.ok(text.includes("keeps state: yes, per credential, in this project's database (listen-fire modules state list)"), text);
});

test('a package that does not declare the state its component imports is refused at check, naming both', () => {
  const { dir, env } = setUp({ keeper: { name: '@lf/keeper', version: '0.0.0', lf: { component: 'keeper.wasm', reaches: [] } }, uses: 'keeper' });
  const checked = inProject(dir, env, 'check');
  assert.notEqual(checked.code, 0, checked.out);
  assert.ok(checked.out.includes('declares capabilities [] in its package, but its component imports [state]'), checked.out);
});

test('a module of an older world, which imports no handle, checks and runs as before', () => {
  const { dir, env } = setUp({ keeper: KEEPER, uses: 'reacher' });
  const checked = inProject(dir, env, 'check');
  assert.equal(checked.code, 0, checked.out);
  const ran = inProject(dir, env, 'run', 'look');
  assert.equal(ran.code, 0, ran.out);
});
