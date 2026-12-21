// `listen-fire add` of a Node module from the modules list, end to end: the real binary reads the entry
// from a list in memory, runs this machine's npm against an npm registry stand in on loopback, and
// checks what npm placed. The packages are made by the test (a few lines each) and never leave this
// machine. npm runs with a scratch HOME, cache and user config file, so no setting or token of this
// machine's user is read or sent. Without node 24 and npm on the path, every test skips by name.

import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfNow } from './example';
import { startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { lfBinary } from './lf_bin';

const NAME = '@acme/doc';
const PACKAGE = '@lf-test/doc-module';
const DEP = 'lf-fixture-dep';

/** This machine's node and npm, when node is 24 or later and npm sits beside it. */
function nodeAndNpm(): { node: string; npmCli: string } | undefined {
  const found = spawnSync('node', ['-p', 'process.execPath + "\\n" + process.versions.node'], { encoding: 'utf8' });
  if (found.status !== 0) return undefined;
  const [node, version] = found.stdout.trim().split('\n');
  if (node === undefined || Number(version?.split('.')[0]) < 24) return undefined;
  const npmCli = join(dirname(realpathSync(node)), '..', 'lib', 'node_modules', 'npm', 'bin', 'npm-cli.js');
  return existsSync(npmCli) ? { node, npmCli } : undefined;
}

const TOOLS = nodeAndNpm();
const SKIP = TOOLS === undefined ? 'skipped: needs node 24 or later with its npm on the path' : false;

const closing: (() => Promise<void>)[] = [];
after(async () => {
  await Promise.all(closing.map((close) => close()));
});

const integrityOf = (bytes: Buffer): string => `sha512-${createHash('sha512').update(bytes).digest('base64')}`;

/** A package folder packed as npm packs one: a gzipped tar whose entries sit under `package/`. */
function pack(scratch: string, files: Record<string, string>): Buffer {
  const dir = mkdtempSync(join(scratch, 'pack-'));
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, 'package', path)), { recursive: true });
    writeFileSync(join(dir, 'package', path), text);
  }
  const tarball = join(dir, 'out.tgz');
  const made = spawnSync('tar', ['-czf', tarball, '-C', dir, 'package'], { encoding: 'utf8' });
  assert.equal(made.status, 0, made.stderr);
  return readFileSync(tarball);
}

interface Registry {
  url: string;
  /** Serves `version` of `name`; its packument names the tarball's own integrity. */
  publish(name: string, version: string, manifest: Record<string, unknown>, tarball: Buffer): void;
  tarballUrl(name: string, version: string): string;
}

/** An npm registry stand in: packuments and tarballs, on loopback, from memory. */
async function startNpmRegistry(): Promise<Registry> {
  const packuments = new Map<string, { name: string; 'dist-tags': Record<string, string>; versions: Record<string, unknown> }>();
  const tarballs = new Map<string, Buffer>();
  const server = createServer((request, response) => {
    const path = decodeURIComponent(request.url ?? '');
    const tarball = tarballs.get(path);
    if (tarball !== undefined) {
      response.writeHead(200, { 'content-type': 'application/octet-stream' });
      return void response.end(tarball);
    }
    const packument = packuments.get(path.slice(1));
    if (packument === undefined) {
      response.writeHead(404, { 'content-type': 'application/json' });
      return void response.end('{"error":"Not found"}');
    }
    response.writeHead(200, { 'content-type': 'application/json' });
    response.end(JSON.stringify(packument));
  });
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  closing.push(() => new Promise<void>((done) => server.close(() => done())));
  const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  const tarballPath = (name: string, version: string) => `/${name}/-/${name.split('/').pop()}-${version}.tgz`;
  return {
    url,
    tarballUrl: (name, version) => `${url}${tarballPath(name, version)}`,
    publish(name, version, manifest, tarball) {
      const held = packuments.get(name) ?? { name, 'dist-tags': {}, versions: {} };
      held.versions[version] = { ...manifest, name, version, dist: { tarball: `${url}${tarballPath(name, version)}`, integrity: integrityOf(tarball) } };
      held['dist-tags'].latest = version;
      packuments.set(name, held);
      tarballs.set(tarballPath(name, version), tarball);
    },
  };
}

interface World {
  dir: string;
  scratch: string;
  list: FakeModulesList;
  registry: Registry;
  /** Where the dependency's install script would write, had npm run it. */
  marker: string;
  env: Record<string, string>;
}

const LIST_ENTRY = (versions: Record<string, unknown>) =>
  JSON.stringify({ name: NAME, hosts: ['doc.example'], node: { package: PACKAGE, start: 'lf-external.yaml', versions } });

/** The facts a list entry records for a version, with npm's integrity of `tarball`. */
const facts = (integrity: string) => ({
  integrity,
  engines: '>=24',
  packages: 2,
  installedBytes: 4096,
  installScripts: [`${DEP}@1.0.0`],
  source: 'https://github.com/acme/doc',
  revision: 'abc1234',
});

/**
 * A project; a list; an npm registry holding the dependency (whose install script would write the marker) and
 * `@lf-test/doc-module` 1.0.0 with its shrinkwrap, and 1.1.0 without one; and a scratch npm user config file that
 * points at the registry and, as a person's own might, turns install scripts on.
 */
async function world(userConfig: Record<string, string> = {}): Promise<World> {
  const scratch = mkdtempSync(join(tmpdir(), 'lf-node-install-'));
  const list = await startFakeModulesList();
  closing.push(() => list.close());
  const registry = await startNpmRegistry();
  const marker = join(scratch, 'the-install-script-ran');
  const depManifest = { name: DEP, version: '1.0.0', main: 'index.js', scripts: { postinstall: `node -e 'require("fs").writeFileSync(${JSON.stringify(marker)}, "ran")'` } };
  const dep = pack(scratch, { 'package.json': JSON.stringify(depManifest), 'index.js': 'module.exports = 1;\n' });
  registry.publish(DEP, '1.0.0', { ...depManifest, hasInstallScript: true }, dep);
  const top = (version: string, withShrinkwrap: boolean) => {
    const manifest = { name: PACKAGE, version, main: 'index.js', dependencies: { [DEP]: '1.0.0' }, engines: { node: '>=24' } };
    const shrinkwrap = {
      name: PACKAGE,
      version,
      lockfileVersion: 3,
      requires: true,
      packages: {
        '': { name: PACKAGE, version, dependencies: { [DEP]: '1.0.0' } },
        [`node_modules/${DEP}`]: { version: '1.0.0', resolved: registry.tarballUrl(DEP, '1.0.0'), integrity: integrityOf(dep), hasInstallScript: true },
      },
    };
    const files: Record<string, string> = {
      'package.json': JSON.stringify(manifest),
      'index.js': `module.exports = require(${JSON.stringify(DEP)});\n`,
      'lf-external.yaml': 'name: doc\nkind: adapter\ncommand: node\nargs: [index.js]\n',
    };
    if (withShrinkwrap) files['npm-shrinkwrap.json'] = JSON.stringify(shrinkwrap);
    const tarball = pack(scratch, files);
    registry.publish(PACKAGE, version, manifest, tarball);
    return tarball;
  };
  top('1.0.0', true);
  top('1.1.0', false);
  const home = join(scratch, 'home');
  mkdirSync(home);
  const npmrc = join(scratch, 'npmrc');
  const config = { registry: `${registry.url}/`, 'ignore-scripts': 'false', 'fetch-retries': '0', 'update-notifier': 'false', ...userConfig };
  writeFileSync(npmrc, Object.entries(config).map(([key, value]) => `${key}=${value}\n`).join(''));
  writeFileSync(join(scratch, 'globalnpmrc'), '');
  const parent = join(scratch, 'projects');
  mkdirSync(parent);
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  const env = {
    PATH: process.env.PATH ?? '',
    HOME: home,
    LF_MODULES_LIST: list.base,
    LF_CACHE_DIR: join(scratch, 'lf-cache'),
    npm_config_userconfig: npmrc,
    npm_config_globalconfig: join(scratch, 'globalnpmrc'),
    npm_config_cache: join(scratch, 'npm-cache'),
    // A person's environment may turn scripts on too; the command line listen-fire gives npm wins over both.
    npm_config_ignore_scripts: 'false',
  };
  return { dir: join(parent, 'proj'), scratch, list, registry, marker, env };
}

/** listen-fire with exactly `env`: nothing of this machine's npm settings comes through the test's own environment.
 *  Run without blocking, since the list and the registry answer from this process. */
async function run(at: World, args: string[], env: Record<string, string> = {}): Promise<{ code: number; out: string }> {
  const child = spawn(lfBinary(), args, { cwd: at.dir, stdio: ['ignore', 'pipe', 'pipe'], env: { ...at.env, NODE_NO_WARNINGS: '1', ...env } });
  let out = '';
  child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
  child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
  const code = await new Promise<number>((done) => child.on('close', (status) => done(status ?? -1)));
  return { code, out };
}

function lockOf(dir: string): { modules: Record<string, Record<string, unknown>> } {
  return JSON.parse(readFileSync(join(dir, 'lf.lock'), 'utf8'));
}

/** Nothing of the module is left: no folder for it, no partial folder, and `lf.lock` as it was. */
function nothingLeft(at: World, lockBefore: string | undefined): void {
  const modules = join(at.dir, 'lf-modules');
  const left = existsSync(modules) ? readdirSync(modules) : [];
  assert.deepEqual(left, [], `lf-modules/ holds ${left.join(', ')}`);
  assert.equal(existsSync(join(at.dir, 'lf.lock')) ? readFileSync(join(at.dir, 'lf.lock'), 'utf8') : undefined, lockBefore);
}

function listed(at: World, version: string, integrity: string): void {
  at.list.put(NAME, LIST_ENTRY({ [version]: facts(integrity) }));
}

const publishedIntegrity = async (at: World, version: string): Promise<string> => {
  const packument = await (await fetch(`${at.registry.url}/${encodeURIComponent(PACKAGE)}`)).json();
  return packument.versions[version].dist.integrity;
};

test('add installs the package into lf-modules and pins its integrity', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = await publishedIntegrity(at, '1.0.0');
  listed(at, '1.0.0', integrity);
  writeFileSync(join(at.dir, 'package.json'), '{"name": "the-persons-own"}\n');
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.match(added.out, /@acme\/doc 1\.0\.0 is a Node module: npm installs it and its packages as your user, and listen-fire does not limit what it does\./);
  const folder = join(at.dir, 'lf-modules', '@acme', 'doc');
  assert.ok(existsSync(join(folder, 'node_modules', PACKAGE, 'lf-external.yaml')), added.out);
  assert.ok(existsSync(join(folder, 'node_modules', PACKAGE, 'npm-shrinkwrap.json')), 'npm keeps the shrinkwrap in the installed package');
  assert.ok(existsSync(join(folder, 'node_modules', DEP, 'index.js')), 'the dependency the shrinkwrap names is installed');
  assert.deepEqual(lockOf(at.dir).modules[NAME], {
    listed: true,
    node: { engines: '>=24', integrity, package: PACKAGE, start: 'lf-external.yaml' },
    range: '1',
    version: '1.0.0',
  });
  assert.equal(readFileSync(join(at.dir, 'package.json'), 'utf8'), '{"name": "the-persons-own"}\n', "npm never writes into the person's own package.json");
  assert.deepEqual(readdirSync(join(at.dir, 'lf-modules')), ['@acme'], 'no partial folder is left');
  const again = await run(at, ['install']);
  assert.equal(again.code, 0, again.out);
  assert.match(again.out, /@acme\/doc 1\.0\.0: already installed/);
});

test("a published file that differs from the entry's integrity is refused and the folder removed", { skip: SKIP }, async () => {
  const at = await world();
  const listedIntegrity = integrityOf(Buffer.from('the file the list reviewed'));
  listed(at, '1.0.0', listedIntegrity);
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, new RegExp(`npm installed ${PACKAGE}@1\\.0\\.0 with integrity ${(await publishedIntegrity(at, '1.0.0')).replace(/[+/]/g, '\\$&')}, but the modules list records ${listedIntegrity.replace(/[+/]/g, '\\$&')}\\. Nothing from it ran\\.`));
  assert.match(refused.out, /\(NODE_MODULE_INTEGRITY_MISMATCH\)/);
  nothingLeft(at, undefined);
});

test('a version without npm-shrinkwrap.json is refused', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, '1.1.0', await publishedIntegrity(at, '1.1.0'));
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.1\.0 holds no npm-shrinkwrap\.json, so the packages under it are not fixed by its version\. Nothing from it ran\./);
  assert.match(refused.out, /\(NODE_MODULE_SHRINKWRAP_MISSING\)/);
  nothingLeft(at, undefined);
});

test("a dependency's install script does not run", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, '1.0.0', await publishedIntegrity(at, '1.0.0'));
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.ok(existsSync(join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules', DEP, 'package.json')));
  assert.equal(existsSync(at.marker), false, "the dependency's postinstall ran, though the user config and the environment turn scripts on");
});

test('no npm is refused by name before anything is written', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, '1.0.0', await publishedIntegrity(at, '1.0.0'));
  // A path that holds node and nothing else.
  const bin = join(at.scratch, 'only-node');
  mkdirSync(bin);
  writeFileSync(join(bin, 'node'), `#!/bin/sh\nexec ${JSON.stringify(TOOLS?.node)} "$@"\n`);
  chmodSync(join(bin, 'node'), 0o755);
  const refused = await run(at, ['add', NAME, '--yes'], { PATH: bin });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 is a Node module, which listen-fire installs with npm 10 or later, and npm is not on this machine \(LF_NPM names another npm\)\. Nothing was added\. \(NODE_MODULE_NPM_MISSING\)/);
  nothingLeft(at, undefined);
});

test('a machine without node 24 is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, '1.0.0', await publishedIntegrity(at, '1.0.0'));
  const bin = join(at.scratch, 'old-node');
  mkdirSync(bin);
  writeFileSync(join(bin, 'node'), '#!/bin/sh\necho v22.1.0\n');
  chmodSync(join(bin, 'node'), 0o755);
  // npm itself runs on the real node, so only the module's node is the old one.
  const npm = join(at.scratch, 'npm');
  writeFileSync(npm, `#!/bin/sh\nexec ${JSON.stringify(TOOLS?.node)} ${JSON.stringify(TOOLS?.npmCli)} "$@"\n`);
  chmodSync(npm, 0o755);
  const refused = await run(at, ['add', NAME, '--yes'], { PATH: bin, LF_NPM: npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 runs on node >=24, and this machine has v22\.1\.0\. Install a node in that range, then run the command again\. Nothing was added\. \(NODE_MODULE_NODE_MISSING\)/);
  nothingLeft(at, undefined);
});

test('no network: NODE_MODULE_NOT_FETCHED and lf.lock unchanged', { skip: SKIP }, async () => {
  const at = await world({ registry: 'http://127.0.0.1:9/' });
  listed(at, '1.0.0', await publishedIntegrity(at, '1.0.0'));
  writeFileSync(join(at.dir, 'lf.lock'), '{\n  "lockVersion": 2,\n  "modules": {}\n}\n');
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.0\.0 could not be installed: npm stopped with exit code \d+; its output is above\. Nothing was added\. \(NODE_MODULE_NOT_FETCHED\)/);
  nothingLeft(at, '{\n  "lockVersion": 2,\n  "modules": {}\n}\n');
});
