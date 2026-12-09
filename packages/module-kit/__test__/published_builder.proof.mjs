// Packs the kit and its runtime, installs the kit's tarball into a fresh
// module folder offline, and builds a component with the installed builder:
// first without the build tools (a host's install), then with them (an author's).
// Run by hand: node --test packages/module-kit/__test__/published_builder.proof.mjs
// Run it with node, never through a pnpm script: pnpm sets NODE_PATH to this
// workspace's modules, where the build tools are, and the host half would find them.
// Nothing is fetched: a package missing from the local store fails the install.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';
import { fileURLToPath } from 'node:url';

const repo = resolve(fileURLToPath(import.meta.url), '../../../..');
const kitManifest = JSON.parse(readFileSync(join(repo, 'packages/module-kit/package.json'), 'utf8'));
const TOOLS = ['esbuild', 'componentize-qjs'];

function run(command, args, cwd) {
  const done = spawnSync(command, args, { cwd, encoding: 'utf8', env: { ...process.env, npm_config_offline: 'true', NODE_PATH: '' } });
  return done;
}

function pack(pkg, destination) {
  const done = run('corepack', ['pnpm', 'pack', '--pack-destination', destination], join(repo, pkg));
  assert.equal(done.status, 0, done.stderr);
  return readdirSync(destination).map((f) => join(destination, f)).find((f) => f.includes(pkg.split('/')[1]));
}

const work = mkdtempSync(join(tmpdir(), 'lf-published-builder-'));
after(() => rmSync(work, { recursive: true, force: true }));
const tarballs = join(work, 'tarballs');
mkdirSync(tarballs);
const runtimeTarball = pack('packages/module-runtime', tarballs);
const kitTarball = pack('packages/module-kit', tarballs);

function makeEcho(name, devDependencies) {
  const echo = join(work, name);
  mkdirSync(echo);
  writeFileSync(
    join(echo, 'package.json'),
    JSON.stringify({
      name: 'echo',
      private: true,
      lf: { component: 'dist/echo.wasm' },
      dependencies: { '@listen-fire/module-kit': `file:${kitTarball}` },
      devDependencies,
      pnpm: { overrides: { '@listen-fire/module-runtime': `file:${runtimeTarball}` } },
      overrides: { '@listen-fire/module-runtime': `file:${runtimeTarball}` },
    }),
  );
  writeFileSync(join(echo, 'component.ts'), 'export const adapter = { async handle(_tenant: string, envelope: string): Promise<string> { return envelope; } };\n');
  return echo;
}

const versions = Object.fromEntries(TOOLS.map((tool) => [tool, kitManifest.devDependencies[tool]]));
const WASM_MAGIC = [0x00, 0x61, 0x73, 0x6d];

test('a host that installs the kit gets neither build tool, and the builder says what to add', () => {
  const echo = makeEcho('echo-host', {});
  const install = run('corepack', ['pnpm', 'install', '--offline'], echo);
  assert.equal(install.status, 0, install.stderr);
  const kitDir = realpathSync(join(echo, 'node_modules/@listen-fire/module-kit'));
  const fromKit = createRequire(join(kitDir, 'package.json'));
  for (const tool of TOOLS) assert.throws(() => fromKit.resolve(tool), { code: 'MODULE_NOT_FOUND' }, `${tool} resolves from the installed kit`);
  const built = run(join(kitDir, 'dist/component/build.mjs'), [], echo);
  assert.notEqual(built.status, 0);
  assert.ok(
    built.stderr.includes(
      `lf-build-component needs esbuild and componentize-qjs, which this package does not have. The module kit uses them only to build a module. Add them to the module's development dependencies: "esbuild@^${versions.esbuild}" and "componentize-qjs@^${versions['componentize-qjs']}". With npm: npm install --save-dev "esbuild@^${versions.esbuild}" "componentize-qjs@^${versions['componentize-qjs']}"`,
    ),
    built.stderr,
  );
  assert.equal(existsSync(join(echo, 'dist')), false);
});

test('an author who adds the tools builds the component with pnpm', () => {
  const echo = makeEcho('echo-author', versions);
  const install = run('corepack', ['pnpm', 'install', '--offline'], echo);
  assert.equal(install.status, 0, install.stderr);
  const builder = join(echo, 'node_modules/@listen-fire/module-kit/dist/component/build.mjs');
  const direct = spawnSync(builder, [], { cwd: echo });
  assert.equal(direct.status, 0, direct.stderr.toString());
  assert.deepEqual([...readFileSync(join(echo, 'dist/echo.wasm')).subarray(0, 4)], WASM_MAGIC);
  rmSync(join(echo, 'dist'), { recursive: true });
  const linked = spawnSync(join(echo, 'node_modules/.bin/lf-build-component'), [], { cwd: echo });
  assert.equal(linked.status, 0, linked.stderr.toString());
  assert.ok(existsSync(join(echo, 'dist/echo.wasm')));
});

// Authors outside this repository mostly use npm; it runs only when its cache
// already holds every package, since nothing may be fetched.
test('an author who adds the tools builds the component with npm', (t) => {
  const echo = makeEcho('echo-npm', versions);
  const install = run('npm', ['install', '--offline', '--no-audit', '--no-fund'], echo);
  if (install.status !== 0 && install.stderr.includes('ENOTCACHED')) {
    t.skip(`npm's cache does not hold every package (ENOTCACHED): ${install.stderr.split('\n').filter((line) => line.startsWith('npm error')).slice(0, 2).join(' ')}`);
    return;
  }
  assert.equal(install.status, 0, install.stderr);
  const linked = spawnSync(join(echo, 'node_modules/.bin/lf-build-component'), [], { cwd: echo });
  assert.equal(linked.status, 0, linked.stderr.toString());
  assert.deepEqual([...readFileSync(join(echo, 'dist/echo.wasm')).subarray(0, 4)], WASM_MAGIC);
});
