// Packs the kit and its runtime, installs the kit's tarball into a fresh
// module folder offline, and builds a component with the installed builder:
// first without the build tools (a host's install), then with them (an author's).
// The author's module is docs/writing-a-module.md's own (test-modules/weather),
// so every path of the kit it imports is proven served by the tarball.
// Run by hand: node --test packages/module-kit/__test__/published_builder.proof.mjs
// Run it with node, never through a pnpm script: pnpm sets NODE_PATH to this
// workspace's modules, where the build tools are, and the host half would find them.
// Nothing is fetched: a package missing from the local store fails the install.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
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

/** A module folder outside this repository that installs the packed kit. */
function makeModule(folder, manifest) {
  const dir = join(work, folder);
  mkdirSync(dir);
  writeFileSync(
    join(dir, 'package.json'),
    JSON.stringify({
      private: true,
      ...manifest,
      dependencies: { '@listen-fire/module-kit': `file:${kitTarball}`, ...manifest.dependencies },
      pnpm: { overrides: { '@listen-fire/module-runtime': `file:${runtimeTarball}` } },
      overrides: { '@listen-fire/module-runtime': `file:${runtimeTarball}` },
    }),
  );
  return dir;
}

function makeEcho(folder) {
  const echo = makeModule(folder, { name: 'echo', lf: { component: 'dist/echo.wasm' } });
  writeFileSync(join(echo, 'component.ts'), 'export const adapter = { async handle(_tenant: string, envelope: string): Promise<string> { return envelope; } };\n');
  return echo;
}

const weatherSource = join(repo, 'test-modules/weather');
const weatherManifest = JSON.parse(readFileSync(join(weatherSource, 'package.json'), 'utf8'));

/** The page's module as its author has it: their own package.json, the
 *  engine contracts beside the kit (installed as the kit's peers are), and
 *  the build tools the builder asks for. */
function makeWeather(folder) {
  const weather = makeModule(folder, {
    name: weatherManifest.name,
    version: weatherManifest.version,
    lf: weatherManifest.lf,
    dependencies: { '@listen-fire/engine-contracts': kitManifest.peerDependencies['@listen-fire/engine-contracts'] },
    devDependencies: versions,
  });
  copyFileSync(join(weatherSource, 'component.ts'), join(weather, 'component.ts'));
  return weather;
}

const versions = Object.fromEntries(TOOLS.map((tool) => [tool, kitManifest.devDependencies[tool]]));
const WASM_MAGIC = [0x00, 0x61, 0x73, 0x6d];

test('a host that installs the kit gets neither build tool, and the builder says what to add', () => {
  const echo = makeEcho('echo-host');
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

test('an author who adds the tools builds the page\'s module with pnpm', () => {
  const weather = makeWeather('weather-pnpm');
  const install = run('corepack', ['pnpm', 'install', '--offline'], weather);
  assert.equal(install.status, 0, install.stderr);
  const builder = join(weather, 'node_modules/@listen-fire/module-kit/dist/component/build.mjs');
  const direct = spawnSync(builder, [], { cwd: weather });
  assert.equal(direct.status, 0, direct.stderr.toString());
  assert.deepEqual([...readFileSync(join(weather, 'dist/weather.wasm')).subarray(0, 4)], WASM_MAGIC);
  rmSync(join(weather, 'dist'), { recursive: true });
  const linked = spawnSync(join(weather, 'node_modules/.bin/lf-build-component'), [], { cwd: weather });
  assert.equal(linked.status, 0, linked.stderr.toString());
  assert.ok(existsSync(join(weather, 'dist/weather.wasm')));
});

// Authors outside this repository mostly use npm; it runs only when its cache
// already holds every package, since nothing may be fetched.
test('an author who adds the tools builds the page\'s module with npm', (t) => {
  const weather = makeWeather('weather-npm');
  const install = run('npm', ['install', '--offline', '--no-audit', '--no-fund'], weather);
  if (install.status !== 0 && install.stderr.includes('ENOTCACHED')) {
    t.skip(`npm's cache does not hold every package (ENOTCACHED): ${install.stderr.split('\n').filter((line) => line.startsWith('npm error')).slice(0, 2).join(' ')}`);
    return;
  }
  assert.equal(install.status, 0, install.stderr);
  const linked = spawnSync(join(weather, 'node_modules/.bin/lf-build-component'), [], { cwd: weather });
  assert.equal(linked.status, 0, linked.stderr.toString());
  assert.deepEqual([...readFileSync(join(weather, 'dist/weather.wasm')).subarray(0, 4)], WASM_MAGIC);
});
