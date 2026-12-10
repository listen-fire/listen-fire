// Packs the kit, its runtime and the packages they sit on (engine contracts
// and the language package), installs the kit's tarball into a fresh
// module folder offline, and builds a component with the installed builder:
// first without the build tools (a host's install), then with them (an author's).
// The author's module is docs/writing-a-module.md's own (test-modules/weather),
// so every path of the kit it imports is proven served by the tarball, and
// its types are checked against the tarball's declarations.
// Run by hand: LF_BIN=<a listen-fire binary> node --test packages/module-kit/__test__/published_builder.proof.mjs
// Without LF_BIN, the test that runs the built component in listen-fire is skipped.
// Run it with node, never through a pnpm script: pnpm sets NODE_PATH to this
// workspace's modules, where the build tools are, and the host half would find them.
// Its installs run offline, against this machine's package store, which must
// already hold the third party packages; a package missing from it fails the install.

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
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
// The registry's copies were built against an older zod than this checkout's,
// so the author folder takes these from this checkout or it proves nothing about it.
const contractsTarball = pack('packages/engine-contracts', tarballs);
const languageTarball = pack('packages/movement-lang', tarballs);
const PACKED = {
  '@listen-fire/module-runtime': runtimeTarball,
  '@listen-fire/module-kit': kitTarball,
  '@listen-fire/engine-contracts': contractsTarball,
  '@listen-fire/movement-lang': languageTarball,
};
const FROM_THIS_CHECKOUT = {
  '@listen-fire/module-runtime': `file:${runtimeTarball}`,
  '@listen-fire/engine-contracts': `file:${contractsTarball}`,
  '@listen-fire/movement-lang': `file:${languageTarball}`,
};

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
      pnpm: { overrides: FROM_THIS_CHECKOUT },
      overrides: FROM_THIS_CHECKOUT,
    }),
  );
  return dir;
}

const integrityOf = (file) => `sha512-${createHash('sha512').update(readFileSync(file)).digest('base64')}`;

/** What each package manager's lock file records as the integrity of each
 *  installed package. A version number can be equal by accident; a hash of
 *  the tarball cannot. */
const LOCKED_INTEGRITY = {
  pnpm(dir) {
    const lock = readFileSync(join(dir, 'pnpm-lock.yaml'), 'utf8');
    return (name) => lock.match(new RegExp(String.raw`^  '${name}@file:[^\n]*':\n    resolution: \{integrity: (\S+?),`, 'm'))?.[1];
  },
  npm(dir) {
    const { packages } = JSON.parse(readFileSync(join(dir, 'package-lock.json'), 'utf8'));
    return (name) => packages[`node_modules/${name}`]?.integrity;
  },
};

/** Fails, naming the package, when the folder holds a copy other than the one packed here:
 *  an override that did not apply would leave the registry's. */
function assertPackedHere(dir, manager, names = Object.keys(PACKED)) {
  const locked = LOCKED_INTEGRITY[manager](dir);
  for (const name of names) {
    const tarball = PACKED[name];
    assert.equal(locked(name), integrityOf(tarball), `${name} in ${dir} is not the copy packed from this checkout (${tarball}); the ${manager} lock file records ${locked(name) ?? 'none'}`);
  }
}

function makeEcho(folder) {
  const echo = makeModule(folder, { name: 'echo', lf: { component: 'dist/echo.wasm' } });
  writeFileSync(join(echo, 'component.ts'), 'export const adapter = { async handle(_tenant: string, envelope: string): Promise<string> { return envelope; } };\n');
  return echo;
}

const weatherSource = join(repo, 'test-modules/weather');
const weatherManifest = JSON.parse(readFileSync(join(weatherSource, 'package.json'), 'utf8'));

// The smallest an author writes. `module` must not be left to the target's
// default, whose resolution finds no package. Library checks stay on: the
// declarations of what an author installs must hold against what they install.
const AUTHOR_TSCONFIG = { compilerOptions: { target: 'es2022', module: 'preserve', strict: true, noEmit: true } };

/** The page's module as its author has it: their own package.json and
 *  tsconfig, the engine contracts beside the kit (installed as the kit's peers
 *  are), the build tools the builder asks for, and TypeScript. */
function makeWeather(folder) {
  const weather = makeModule(folder, {
    name: weatherManifest.name,
    version: weatherManifest.version,
    lf: weatherManifest.lf,
    // npm refuses an override that differs from a direct dependency's range, so the tarball is the dependency itself.
    dependencies: { '@listen-fire/engine-contracts': FROM_THIS_CHECKOUT['@listen-fire/engine-contracts'] },
    // @types/node because the kit's and runtime's declarations name node:stream, node:http and Buffer; the page's module lists it too.
    devDependencies: { ...versions, typescript: kitManifest.devDependencies.typescript, '@types/node': weatherManifest.devDependencies['@types/node'] },
  });
  copyFileSync(join(weatherSource, 'component.ts'), join(weather, 'component.ts'));
  writeFileSync(join(weather, 'tsconfig.json'), JSON.stringify(AUTHOR_TSCONFIG));
  return weather;
}

function assertTypeChecks(weather) {
  const checked = run(join(weather, 'node_modules/.bin/tsc'), ['-p', '.'], weather);
  assert.equal(checked.status, 0, `${checked.stdout}${checked.stderr}`);
}

const versions = Object.fromEntries(TOOLS.map((tool) => [tool, kitManifest.devDependencies[tool]]));
const WASM_MAGIC = [0x00, 0x61, 0x73, 0x6d];

test('a host that installs the kit gets neither build tool, and the builder says what to add', () => {
  const echo = makeEcho('echo-host');
  const install = run('corepack', ['pnpm', 'install', '--offline'], echo);
  assert.equal(install.status, 0, install.stderr);
  // A host installs the kit alone: its peers, the other three, are an author's to add.
  assertPackedHere(echo, 'pnpm', ['@listen-fire/module-kit']);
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
  assertPackedHere(weather, 'pnpm');
  const builder = join(weather, 'node_modules/@listen-fire/module-kit/dist/component/build.mjs');
  const direct = spawnSync(builder, [], { cwd: weather });
  assert.equal(direct.status, 0, direct.stderr.toString());
  assert.deepEqual([...readFileSync(join(weather, 'dist/weather.wasm')).subarray(0, 4)], WASM_MAGIC);
  rmSync(join(weather, 'dist'), { recursive: true });
  const linked = spawnSync(join(weather, 'node_modules/.bin/lf-build-component'), [], { cwd: weather });
  assert.equal(linked.status, 0, linked.stderr.toString());
  assert.ok(existsSync(join(weather, 'dist/weather.wasm')));
  assertTypeChecks(weather);
});

// The component an author builds is not the one this workspace builds (every
// kit file in it is CommonJS), so it is loaded and called here, not assumed.
// It runs on the pnpm half's build: both halves build from the same tarball.
test('the component built from the packed kit passes modules test against its fake', { skip: process.env.LF_BIN === undefined && 'set LF_BIN to a listen-fire binary to run the component built from the packed kit' }, () => {
  const weather = join(work, 'weather-pnpm');
  assert.ok(existsSync(join(weather, 'dist/weather.wasm')), 'the pnpm half built no component');
  cpSync(join(weatherSource, 'fake.mjs'), join(weather, 'fake.mjs'));
  const tested = spawnSync(process.env.LF_BIN, ['modules', 'test', './weather-pnpm'], {
    cwd: work,
    encoding: 'utf8',
    env: { ...process.env, NODE_NO_WARNINGS: '1', NODE_PATH: '', LF_CACHE_DIR: join(work, 'cache') },
  });
  const out = `${tested.stdout}${tested.stderr}`;
  assert.equal(tested.status, 0, out);
  const shown = out.replace(/^@acme\/weather tested by listen-fire \S+\n/, '').replace(/gave up after (\d+) tries, [\d.]+ s/, 'gave up after $1 tries, <seconds> s');
  assert.equal(
    shown,
    [
      '',
      "the fake rests on           documentation only: nothing a program can check, so the review must check each field against the vendor's pages",
      'covered                     1 of 1 collections, 0 of 0 links, 0 of 0 creates',
      'messages                    not checked: there is no description of the vendor to check them against',
      'clean run                   pass',
      'slow down                   pass (waited 1.0 s, as asked)',
      'server error on reads       pass',
      'server error on writes      not run: it has no program to run',
      'lost answer on reads        pass',
      'lost answer on writes       not run: it has no program to run',
      'fails every time on reads   pass (gave up after 4 tries, <seconds> s)',
      'fails every time on writes  not run: it has no program to run',
      'not signed in               pass (1 try, error names the connection kit_test)',
      '',
      // listen-fire names the folder by its real path; the system's temporary folder may be a link.
      `no failures. Report written to ${realpathSync(weather)}/kit-report.json`,
      '',
    ].join('\n'),
  );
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
  assertPackedHere(weather, 'npm');
  const linked = spawnSync(join(weather, 'node_modules/.bin/lf-build-component'), [], { cwd: weather });
  assert.equal(linked.status, 0, linked.stderr.toString());
  assert.deepEqual([...readFileSync(join(weather, 'dist/weather.wasm')).subarray(0, 4)], WASM_MAGIC);
  assertTypeChecks(weather);
});
