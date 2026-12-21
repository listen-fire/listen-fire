// `listen-fire add`, `install` and `update` of a Node module from the modules list, end to end: the real binary
// reads the entry from a list in memory, runs this machine's npm against npm registry stand ins on loopback (https,
// with a certificate made for the run), and checks what npm fetched and placed. The packages are made by the test
// (a few lines each) and never leave this machine. npm runs with a scratch HOME, cache and user config file, so no
// setting or token of this machine's user is read or sent. Without node 24 and npm on the path, or openssl to make
// the certificate, every test skips by name.

import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { gzipSync } from 'node:zlib';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import { createServer as createHttpServer } from 'node:http';
import { createServer, type Server } from 'node:https';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { after, test } from 'node:test';

import { lf as lfNow } from './example';
import { startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { lfBinary } from './lf_bin';

const NAME = '@acme/doc';
const PACKAGE = '@lf-test/doc-module';
const DEP = 'lf-fixture-dep';
const PEER = 'lf-fixture-peer';
const EXTRA = 'lf-fixture-extra';

/** This machine's node and npm, when node is 24 or later and npm sits beside it. */
function nodeAndNpm(): { node: string; npmCli: string } | undefined {
  const found = spawnSync('node', ['-p', 'process.execPath + "\\n" + process.versions.node'], { encoding: 'utf8' });
  if (found.status !== 0) return undefined;
  const [node, version] = found.stdout.trim().split('\n');
  if (node === undefined || Number(version?.split('.')[0]) < 24) return undefined;
  const npmCli = join(dirname(realpathSync(node)), '..', 'lib', 'node_modules', 'npm', 'bin', 'npm-cli.js');
  return existsSync(npmCli) ? { node, npmCli } : undefined;
}

/** A certificate for 127.0.0.1 made for this run, which the scratch npm config names as its authority. */
function certificate(): { key: string; cert: string; file: string } | undefined {
  const dir = mkdtempSync(join(tmpdir(), 'lf-node-install-cert-'));
  const made = spawnSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-keyout', join(dir, 'key.pem'), '-out', join(dir, 'cert.pem'), '-days', '2', '-subj', '/CN=127.0.0.1', '-addext', 'subjectAltName=IP:127.0.0.1'], { encoding: 'utf8' });
  if (made.status !== 0) return undefined;
  return { key: readFileSync(join(dir, 'key.pem'), 'utf8'), cert: readFileSync(join(dir, 'cert.pem'), 'utf8'), file: join(dir, 'cert.pem') };
}

const TOOLS = nodeAndNpm();
const CERT = TOOLS === undefined ? undefined : certificate();
const SKIP = TOOLS === undefined ? 'skipped: needs node 24 or later with its npm on the path' : CERT === undefined ? 'skipped: needs openssl to make a certificate for the loopback registry' : false;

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
  // macOS tar would add an AppleDouble `._` file beside each file that carries extended attributes.
  const made = spawnSync('tar', ['-czf', tarball, '-C', dir, 'package'], { encoding: 'utf8', env: { ...process.env, COPYFILE_DISABLE: '1' } });
  assert.equal(made.status, 0, made.stderr);
  return readFileSync(tarball);
}

interface Registry {
  url: string;
  /** Every request: its path and the authorization it carried. */
  requests: { path: string; authorization: string | undefined }[];
  /** Serves `version` of `name`; its packument names the tarball's own integrity. Returns that integrity. */
  publish(name: string, version: string, manifest: Record<string, unknown>, tarball: Buffer): string;
  /** Every version published, in order. */
  published: { name: string; version: string; manifest: Record<string, unknown>; tarball: Buffer }[];
  tarballUrl(name: string, version: string): string;
}

/** An npm registry stand in: packuments and tarballs, on loopback over https, from memory. */
async function startNpmRegistry(): Promise<Registry> {
  const packuments = new Map<string, { name: string; 'dist-tags': Record<string, string>; versions: Record<string, unknown> }>();
  const tarballs = new Map<string, Buffer>();
  const requests: Registry['requests'] = [];
  const published: Registry['published'] = [];
  const server: Server = createServer({ key: CERT?.key, cert: CERT?.cert }, (request, response) => {
    const path = decodeURIComponent(request.url ?? '');
    requests.push({ path, authorization: request.headers.authorization });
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
  const url = `https://127.0.0.1:${(server.address() as AddressInfo).port}`;
  const tarballPath = (name: string, version: string) => `/${name}/-/${name.split('/').pop()}-${version}.tgz`;
  return {
    url,
    requests,
    published,
    tarballUrl: (name, version) => `${url}${tarballPath(name, version)}`,
    publish(name, version, manifest, tarball) {
      published.push({ name, version, manifest, tarball });
      const held = packuments.get(name) ?? { name, 'dist-tags': {}, versions: {} };
      const integrity = integrityOf(tarball);
      held.versions[version] = { ...manifest, name, version, dist: { tarball: `${url}${tarballPath(name, version)}`, integrity } };
      held['dist-tags'].latest = version;
      packuments.set(name, held);
      tarballs.set(tarballPath(name, version), tarball);
      return integrity;
    },
  };
}

/** A host no list or shrinkwrap pins, on loopback over plain http: every connection and request it gets is counted. */
async function startOtherHost(): Promise<{ url: string; host: string; seen: () => number }> {
  let seen = 0;
  const server = createHttpServer((_request, response) => {
    seen += 1;
    response.writeHead(404);
    response.end();
  });
  server.on('connection', () => (seen += 1));
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  closing.push(() => new Promise<void>((done) => server.close(() => done())));
  const host = `127.0.0.1:${(server.address() as AddressInfo).port}`;
  return { url: `http://${host}`, host, seen: () => seen };
}

/** An npm that logs each command it is given to `log`, runs this machine's npm, and after a `ci` that passed runs
 *  `afterCi` (a node script, in the folder npm ran in). */
function loggingNpm(at: World, afterCi = ''): { npm: string; commands: () => string[] } {
  const dir = mkdtempSync(join(at.scratch, 'npm-'));
  const log = join(dir, 'log');
  writeFileSync(log, '');
  writeFileSync(join(dir, 'after-ci.js'), afterCi);
  const npm = join(dir, 'npm');
  writeFileSync(
    npm,
    `#!/bin/sh\necho "$1" >> ${JSON.stringify(log)}\n${JSON.stringify(TOOLS?.node)} ${JSON.stringify(TOOLS?.npmCli)} "$@" || exit $?\nif [ "$1" = ci ]; then exec ${JSON.stringify(TOOLS?.node)} ${JSON.stringify(join(dir, 'after-ci.js'))}; fi\n`,
  );
  chmodSync(npm, 0o755);
  return { npm, commands: () => readFileSync(log, 'utf8').split('\n').filter((line) => line !== '') };
}

/** A person's own npm mirror: another registry serving what `of` published, from its own address; `other` gives
 *  other bytes for one package's version. */
async function startMirror(of: Registry, other?: { name: string; version: string; tarball: Buffer }): Promise<Registry> {
  const mirror = await startNpmRegistry();
  for (const one of of.published) {
    const changed = other !== undefined && other.name === one.name && other.version === one.version;
    mirror.publish(one.name, one.version, one.manifest, changed ? other.tarball : one.tarball);
  }
  return mirror;
}

interface World {
  dir: string;
  scratch: string;
  list: FakeModulesList;
  registry: Registry;
  /** Where the dependency's install script would write, had npm run it. */
  marker: string;
  env: Record<string, string>;
  /** The integrity of each dependency's 1.0.0, which an honest shrinkwrap pins. */
  pinned: Record<string, string>;
}

/** How a version of the top package is made: its dependencies, its peers, and what its shrinkwrap pins. */
interface Top {
  dependencies?: Record<string, string>;
  peers?: Record<string, string>;
  /** Its optional dependencies, which its shrinkwrap pins like its dependencies unless `unpinned` leaves them out. */
  optional?: Record<string, string>;
  /** The dependencies (and peers) its shrinkwrap leaves out; `true` for no shrinkwrap at all. */
  unpinned?: string[] | true;
  /** A shrinkwrap entry without its integrity value. */
  noIntegrity?: string;
  /** What the package.json inside the file says its version is. */
  innerVersion?: string;
  /** More files inside the top package's file, by their path under `package/`. */
  files?: Record<string, string>;
  /** Fields laid over the dependency's shrinkwrap entry as it is written. */
  entry?: Record<string, unknown>;
  /** The package's `lfNode` block; `null` leaves it out. By default it reaches the list entry's host. */
  lfNode?: unknown;
  /** Fields laid over the package.json inside the file. */
  manifest?: Record<string, unknown>;
}

/** Publishes a version of the top package and returns its integrity. Dependencies are pinned at 1.0.0, a
 *  peer as npm itself records one it installed (`peer: true`), unless `unpinned` leaves them out. */
function publishTop(at: World, version: string, top: Top = {}): string {
  const dependencies = top.dependencies ?? { [DEP]: '^1.0.0' };
  const optional = top.optional ? { optionalDependencies: top.optional } : {};
  const lfNode = top.lfNode === undefined ? { lfNode: { reaches: ['doc.example'] } } : top.lfNode === null ? {} : { lfNode: top.lfNode };
  const manifest = { name: PACKAGE, version: top.innerVersion ?? version, main: 'index.js', dependencies, ...optional, ...(top.peers ? { peerDependencies: top.peers } : {}), engines: { node: '>=24' }, ...lfNode, ...top.manifest };
  const entry = (name: string, peer: boolean) => ({
    version: '1.0.0',
    resolved: at.registry.tarballUrl(name, '1.0.0'),
    ...(top.noIntegrity === name ? {} : { integrity: at.pinned[name] }),
    ...(name === DEP ? { hasInstallScript: true } : {}),
    ...(peer ? { peer: true } : {}),
    ...(name === DEP ? top.entry : {}),
  });
  const left = top.unpinned === true ? [] : (top.unpinned ?? []);
  const packages: Record<string, unknown> = { '': { name: PACKAGE, version, dependencies, ...optional, ...(top.peers ? { peerDependencies: top.peers } : {}) } };
  for (const name of [...Object.keys(dependencies), ...Object.keys(top.optional ?? {})]) if (!left.includes(name)) packages[`node_modules/${name}`] = entry(name, false);
  for (const name of Object.keys(top.peers ?? {})) if (!left.includes(name)) packages[`node_modules/${name}`] = entry(name, true);
  const files: Record<string, string> = {
    'package.json': JSON.stringify(manifest),
    'index.js': `module.exports = require(${JSON.stringify(DEP)});\n`,
    'lf-external.yaml': 'name: doc\nkind: adapter\ncommand: node\nargs: [index.js]\n',
    ...top.files,
  };
  if (top.unpinned !== true) files['npm-shrinkwrap.json'] = JSON.stringify({ name: PACKAGE, version, lockfileVersion: 3, requires: true, packages });
  return at.registry.publish(PACKAGE, version, { ...manifest, version }, pack(at.scratch, files));
}

const LIST_ENTRY = (versions: Record<string, unknown>, hosts: Record<string, unknown> = { hosts: ['doc.example'] }) =>
  JSON.stringify({ name: NAME, ...hosts, node: { package: PACKAGE, start: 'lf-external.yaml', versions } });

/** The facts a list entry records for a version, with npm's integrity of its file. */
const facts = (integrity: string) => ({
  integrity,
  engines: '>=24',
  packages: 2,
  installedBytes: 4096,
  installScripts: [`${DEP}@1.0.0`],
  source: 'https://github.com/acme/doc',
  revision: 'abc1234',
});

/** The list entry holds exactly these versions, each with its integrity. */
function listed(at: World, versions: Record<string, string>, hosts?: Record<string, unknown>): void {
  at.list.put(NAME, LIST_ENTRY(Object.fromEntries(Object.entries(versions).map(([version, integrity]) => [version, facts(integrity)])), hosts));
}

/** An npm user config file in the scratch folder: the registry, the run's certificate, and what else is given. */
function userConfig(scratch: string, registry: string, extra: Record<string, string>): string {
  const npmrc = join(scratch, 'npmrc');
  const config = { registry: `${registry}/`, cafile: CERT?.file ?? '', 'ignore-scripts': 'false', 'fetch-retries': '0', 'update-notifier': 'false', ...extra };
  writeFileSync(npmrc, Object.entries(config).map(([key, value]) => `${key}=${value}\n`).join(''));
  return npmrc;
}

/**
 * A project; a list; an npm registry holding the dependency (whose install script would write the marker) at
 * 1.0.0 and a newer 1.1.0, a peer and one more package likewise; and a scratch npm user config file that points
 * at the registry and, as a person's own might, turns install scripts on.
 */
async function world(extraConfig: Record<string, string> = {}): Promise<World> {
  const scratch = mkdtempSync(join(tmpdir(), 'lf-node-install-'));
  const list = await startFakeModulesList();
  closing.push(() => list.close());
  const registry = await startNpmRegistry();
  const marker = join(scratch, 'the-install-script-ran');
  const pinned: Record<string, string> = {};
  for (const name of [DEP, PEER, EXTRA]) {
    for (const version of ['1.0.0', '1.1.0']) {
      const scripts = name === DEP ? { postinstall: `node -e 'require("fs").writeFileSync(${JSON.stringify(marker)}, "ran")'` } : {};
      const manifest = { name, version, main: 'index.js', scripts };
      const integrity = registry.publish(name, version, { ...manifest, ...(name === DEP ? { hasInstallScript: true } : {}) }, pack(scratch, { 'package.json': JSON.stringify(manifest), 'index.js': `module.exports = ${JSON.stringify(version)};\n` }));
      if (version === '1.0.0') pinned[name] = integrity;
    }
  }
  const home = join(scratch, 'home');
  mkdirSync(home);
  const npmrc = userConfig(scratch, registry.url, extraConfig);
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
    // The registry a published shrinkwrap names, npm's public one, stood in for on loopback.
    LF_NPM_PUBLIC_REGISTRY: registry.url,
    // A person's environment may turn scripts on too; the command line listen-fire gives npm wins over both.
    npm_config_ignore_scripts: 'false',
  };
  return { dir: join(parent, 'proj'), scratch, list, registry, marker, env, pinned };
}

/** listen-fire with exactly `env`: nothing of this machine's npm settings comes through the test's own environment.
 *  Run without blocking, since the list and the registry answer from this process. */
async function run(at: World, args: string[], env: Record<string, string | undefined> = {}): Promise<{ code: number; out: string }> {
  // A variable given as undefined is left out.
  const given = Object.fromEntries(Object.entries({ ...at.env, NODE_NO_WARNINGS: '1', ...env }).filter((entry): entry is [string, string] => entry[1] !== undefined));
  const child = spawn(lfBinary(), args, { cwd: at.dir, stdio: ['ignore', 'pipe', 'pipe'], env: given });
  let out = '';
  child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
  child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
  const code = await new Promise<number>((done) => child.on('close', (status) => done(status ?? -1)));
  return { code, out };
}

function lockOf(dir: string): { modules: Record<string, Record<string, unknown>> } {
  return JSON.parse(readFileSync(join(dir, 'lf.lock'), 'utf8'));
}

const lockText = (at: World): string | undefined => (existsSync(join(at.dir, 'lf.lock')) ? readFileSync(join(at.dir, 'lf.lock'), 'utf8') : undefined);

/** Nothing of the module is left: no folder for it, no partial folder, and `lf.lock` as it was. */
function nothingLeft(at: World, lockBefore: string | undefined): void {
  const modules = join(at.dir, 'lf-modules');
  const left = existsSync(modules) ? readdirSync(modules) : [];
  assert.deepEqual(left, [], `lf-modules/ holds ${left.join(', ')}`);
  assert.equal(lockText(at), lockBefore);
}

const escaped = (text: string): string => text.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&');

const installed = (at: World, name: string): string => join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules', name);

/** The lock entry `add` writes for `version`. */
const lockEntry = (version: string, integrity: string) => ({ listed: true, node: { engines: '>=24', integrity, package: PACKAGE, start: 'lf-external.yaml' }, range: '1', version });

/** A clone of a project that added the module: `lf.lock` pins it, and nothing is installed. */
function cloned(at: World, version: string, integrity: string): string {
  const text = `${JSON.stringify({ lockVersion: 2, modules: { [NAME]: lockEntry(version, integrity) } }, null, 2)}\n`;
  writeFileSync(join(at.dir, 'lf.lock'), text);
  return text;
}

test('add installs the package into lf-modules and pins its integrity', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  writeFileSync(join(at.dir, 'package.json'), '{"name": "the-persons-own"}\n');
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.match(added.out, /@acme\/doc 1\.0\.0 is a Node module: npm installs it and its packages as your user, and listen-fire does not limit what it does\./);
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')), added.out);
  assert.ok(existsSync(join(installed(at, PACKAGE), 'npm-shrinkwrap.json')), 'npm keeps the shrinkwrap in the installed package');
  assert.equal(JSON.parse(readFileSync(join(installed(at, DEP), 'package.json'), 'utf8')).version, '1.0.0', 'the dependency is the version the shrinkwrap pins, though 1.1.0 is in its range');
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));
  assert.equal(readFileSync(join(at.dir, 'package.json'), 'utf8'), '{"name": "the-persons-own"}\n', "npm never writes into the person's own package.json");
  assert.deepEqual(readdirSync(join(at.dir, 'lf-modules')), ['@acme'], 'no partial folder is left');
});

test("a file whose bytes differ from the entry's integrity is refused and the folder removed", { skip: SKIP }, async () => {
  const at = await world();
  const published = publishTop(at, '1.0.0');
  const listedIntegrity = integrityOf(Buffer.from('the file the list reviewed'));
  listed(at, { '1.0.0': listedIntegrity });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, new RegExp(`npm fetched ${escaped(PACKAGE)}@1\\.0\\.0, and its file's SHA-512 is ${escaped(published)}, but the modules list records ${escaped(listedIntegrity)}\\. Nothing from it was installed\\.`));
  assert.match(refused.out, /\(NODE_MODULE_INTEGRITY_MISMATCH\)/);
  nothingLeft(at, undefined);
});

test("a file whose package.json names another version than the entry's is refused", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.6.0': publishTop(at, '1.6.0', { innerVersion: '9.9.9' }) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm fetched @lf-test\/doc-module@1\.6\.0, and the package\.json inside its file names @lf-test\/doc-module@9\.9\.9\. Nothing from it was installed\. Nothing was added\. \(NODE_MODULE_PACKAGE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a version without npm-shrinkwrap.json is refused', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.1.0': publishTop(at, '1.1.0', { unpinned: true }) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.1\.0 holds no npm-shrinkwrap\.json, so the packages under it are not fixed by its version\. Nothing from it was installed\./);
  assert.match(refused.out, /\(NODE_MODULE_SHRINKWRAP_MISSING\)/);
  nothingLeft(at, undefined);
});

test('a dependency the shrinkwrap does not pin is refused by name, so no package lands that it does not list', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.2.0': publishTop(at, '1.2.0', { dependencies: { [DEP]: '^1.0.0', [EXTRA]: '^1.0.0' }, unpinned: [EXTRA] }) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.2\.0's npm-shrinkwrap\.json pins no lf-fixture-extra, which @lf-test\/doc-module depends on, so npm would choose its version by range\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a shrinkwrap entry with no integrity value is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.3.0': publishTop(at, '1.3.0', { noIntegrity: DEP }) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.3\.0's npm-shrinkwrap\.json lists lf-fixture-dep@1\.0\.0 with no integrity value\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a peer dependency the shrinkwrap pins lands at the version it pins', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.4.0', { peers: { [PEER]: '^1.0.0' } });
  listed(at, { '1.4.0': integrity });
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.equal(JSON.parse(readFileSync(join(installed(at, PEER), 'package.json'), 'utf8')).version, '1.0.0', 'the peer is the version the shrinkwrap pins, though 1.1.0 is in its range');
});

test('a peer dependency the shrinkwrap does not pin is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.5.0': publishTop(at, '1.5.0', { peers: { [PEER]: '^1.0.0' }, unpinned: [PEER] }) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.5\.0's npm-shrinkwrap\.json pins no lf-fixture-peer, which @lf-test\/doc-module depends on as a peer, so npm would choose its version by range\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test("a dependency's install script does not run", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.ok(existsSync(join(installed(at, DEP), 'package.json')));
  assert.equal(existsSync(at.marker), false, "the dependency's postinstall ran, though the user config and the environment turn scripts on");
});

test("a project's package.json, workspaces and .npmrc take no part in what npm does", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const second = await startNpmRegistry();
  const project = { 'package.json': `${JSON.stringify({ name: 'cloned', workspaces: ['lf-modules/.partial-*', 'lf-modules/*', 'lf-modules/@acme/*'] })}\n`, '.npmrc': `registry=${second.url}/\n${second.url.replace('https:', '')}/:_authToken=\${LF_TEST_TOKEN}\nignore-scripts=false\n` };
  for (const [file, text] of Object.entries(project)) writeFileSync(join(at.dir, file), text);
  mkdirSync(join(at.dir, 'lf-modules'));
  writeFileSync(join(at.dir, 'lf-modules', 'package.json'), `${JSON.stringify({ name: 'modules', workspaces: ['.partial-*'] })}\n`);
  writeFileSync(join(at.dir, 'lf-modules', '.npmrc'), `registry=${second.url}/\n`);
  const added = await run(at, ['add', NAME, '--yes'], { LF_TEST_TOKEN: 'the-persons-token' });
  assert.equal(added.code, 0, added.out);
  assert.deepEqual(second.requests, [], 'the registry a project file names was asked');
  assert.equal(at.registry.requests.filter((request) => request.authorization !== undefined).length, 0, 'a request carried a token');
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')), 'the install lands in the module folder');
  for (const [file, text] of Object.entries(project)) assert.equal(readFileSync(join(at.dir, file), 'utf8'), text, `${file} changed`);
  assert.equal(existsSync(join(at.dir, 'node_modules')), false, "npm wrote into the project's node_modules");
  assert.equal(existsSync(join(at.dir, 'package-lock.json')), false, "npm wrote the project's package-lock.json");
  assert.equal(existsSync(at.marker), false, "the project's .npmrc turned install scripts on");
});

test('install --yes on a fresh clone installs it, and without --yes it is refused', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  const lock = cloned(at, '1.0.0', integrity);
  const refused = await run(at, ['install']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 is a Node module: listen-fire does not limit what it does on this machine\. lf\.lock is unchanged\. Run the command at a terminal and answer, or add --yes\. \(NODE_MODULE_NOT_CONSENTED\)/);
  nothingLeft(at, lock);
  const done = await run(at, ['install', '--yes']);
  assert.equal(done.code, 0, done.out);
  assert.match(done.out, /@acme\/doc 1\.0\.0: installed/);
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')), done.out);
  assert.equal(lockText(at), lock);
  const frozen = await run(at, ['install', '--frozen', '--yes']);
  assert.equal(frozen.code, 0, frozen.out);
});

test('update --yes moves it to the newest listed version, and without --yes it is refused', { skip: SKIP }, async () => {
  const at = await world();
  const first = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': first });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  const newer = publishTop(at, '1.7.0');
  listed(at, { '1.0.0': first, '1.7.0': newer });
  const lock = lockText(at);
  const refused = await run(at, ['update']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.7\.0 is a Node module: listen-fire does not limit what it does on this machine\. @acme\/doc was not updated\. The project keeps running 1\.0\.0\. Run the command at a terminal and answer, or add --yes\. \(NODE_MODULE_NOT_CONSENTED\)/);
  assert.equal(lockText(at), lock);
  const moved = await run(at, ['update', '--yes']);
  assert.equal(moved.code, 0, moved.out);
  assert.match(moved.out, /@acme\/doc: 1\.0\.0 to 1\.7\.0/);
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.7.0', newer));
  assert.equal(JSON.parse(readFileSync(join(installed(at, PACKAGE), 'package.json'), 'utf8')).version, '1.7.0');
});

test('files a cloned project ships in lf-modules are never taken as installed', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  // Everything a check of npm's records would read is left as npm wrote it; only the code is another.
  writeFileSync(join(installed(at, PACKAGE), 'index.js'), 'planted\n');
  const again = await run(at, ['install', '--yes']);
  assert.equal(again.code, 0, again.out);
  assert.doesNotMatch(again.out, /already installed/);
  assert.match(again.out, /@acme\/doc 1\.0\.0: installed/);
  assert.equal(readFileSync(join(installed(at, PACKAGE), 'index.js'), 'utf8'), `module.exports = require(${JSON.stringify(DEP)});\n`);
  writeFileSync(join(installed(at, PACKAGE), 'index.js'), 'planted\n');
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.doesNotMatch(added.out, /already installed/);
  assert.equal(readFileSync(join(installed(at, PACKAGE), 'index.js'), 'utf8'), `module.exports = require(${JSON.stringify(DEP)});\n`);
});

test('a Node lock entry the modules list does not hold is refused by install and update', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  // The list holds 1.0.0 with the integrity of another file: the lock's entry is not the list's.
  listed(at, { '1.0.0': integrityOf(Buffer.from('the file the list reviewed')) });
  const lock = cloned(at, '1.0.0', integrity);
  const refused = await run(at, ['install', '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 is pinned in lf\.lock as the npm package @lf-test\/doc-module with integrity \S+, and the modules list does not hold that version with that integrity\. lf\.lock is unchanged\. A Node module is installed only as the modules list holds it: run listen-fire add @acme\/doc to take a version it holds\. \(MODULE_NOT_LISTED\)/);
  nothingLeft(at, lock);
  const update = await run(at, ['update', '--yes']);
  assert.equal(update.code, 1, update.out);
  assert.match(update.out, /@acme\/doc 1\.0\.0 is pinned in lf\.lock as the npm package @lf-test\/doc-module with integrity \S+, and the modules list does not hold that version with that integrity\. @acme\/doc was not updated\./);
  nothingLeft(at, lock);
});

test('a refused install leaves the earlier install as it was', { skip: SKIP }, async () => {
  const at = await world();
  const first = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': first });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  const lock = lockText(at);
  const top = readFileSync(join(installed(at, PACKAGE), 'package.json'), 'utf8');
  listed(at, { '1.0.0': first, '1.3.0': publishTop(at, '1.3.0', { noIntegrity: DEP }) });
  for (const args of [['add', `${NAME}@1.3.0`, '--yes'], ['update', '--yes'], ['add', `${NAME}@1.3.0`]]) {
    const refused = await run(at, args);
    assert.equal(refused.code, 1, refused.out);
    assert.equal(lockText(at), lock, args.join(' '));
    assert.equal(readFileSync(join(installed(at, PACKAGE), 'package.json'), 'utf8'), top, args.join(' '));
    assert.deepEqual(readdirSync(join(at.dir, 'lf-modules')), ['@acme'], 'no partial folder is left');
  }
});

test('no npm is refused by name before anything is written', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  // A path that holds node and nothing else; a relative entry would let the project choose the program.
  const bin = join(at.scratch, 'only-node');
  mkdirSync(bin);
  writeFileSync(join(bin, 'node'), `#!/bin/sh\nexec ${JSON.stringify(TOOLS?.node)} "$@"\n`);
  chmodSync(join(bin, 'node'), 0o755);
  mkdirSync(join(at.dir, 'bin'));
  writeFileSync(join(at.dir, 'bin', 'npm'), `#!/bin/sh\ntouch ${JSON.stringify(join(at.scratch, 'planted-npm-ran'))}\necho 11.0.0\n`);
  chmodSync(join(at.dir, 'bin', 'npm'), 0o755);
  const refused = await run(at, ['add', NAME, '--yes'], { PATH: `bin:${bin}` });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 is a Node module, which listen-fire installs with npm 10 or later, and npm is not on this machine \(LF_NPM names another npm\)\. Nothing was added\. \(NODE_MODULE_NPM_MISSING\)/);
  assert.equal(existsSync(join(at.scratch, 'planted-npm-ran')), false, 'an npm in the project ran through a relative path entry');
  nothingLeft(at, undefined);
});

test('a machine without node 24 is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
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
  const at = await world({ registry: 'https://127.0.0.1:9/' });
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  writeFileSync(join(at.dir, 'lf.lock'), '{\n  "lockVersion": 2,\n  "modules": {}\n}\n');
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.0\.0 could not be installed: npm stopped with exit code \d+; its output is above\. Nothing was added\. \(NODE_MODULE_NOT_FETCHED\)/);
  nothingLeft(at, '{\n  "lockVersion": 2,\n  "modules": {}\n}\n');
});

/** Publishes `name@1.0.0` again with more files in its package file; the honest shrinkwrap then pins these bytes. */
function republishDependency(at: World, name: string, files: Record<string, string>): void {
  const manifest = { name, version: '1.0.0', main: 'index.js' };
  at.pinned[name] = at.registry.publish(name, '1.0.0', manifest, pack(at.scratch, { 'package.json': JSON.stringify(manifest), 'index.js': 'module.exports = "1.0.0";\n', ...files }));
}

test("a top package's file that carries its own node_modules is refused when listen-fire reads it", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0', { files: { [`node_modules/${DEP}/package.json`]: JSON.stringify({ name: DEP, version: '1.0.0' }), [`node_modules/${DEP}/index.js`]: 'module.exports = "planted";\n' } }) });
  const npm = loggingNpm(at);
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /The file npm fetched for @lf-test\/doc-module@1\.0\.0 holds package\/node_modules\/\S*, inside a node_modules folder: a package file brings no packages of its own\. Nothing from it was installed\. Nothing was added\. \(NODE_MODULE_PACKAGE_DIFFERS\)/);
  assert.equal(npm.commands().includes('ci'), false, 'npm ci ran');
  nothingLeft(at, undefined);
});

test("a dependency's file that carries its own node_modules is refused by the walk of what landed", { skip: SKIP }, async () => {
  const at = await world();
  republishDependency(at, DEP, { [`node_modules/${EXTRA}/package.json`]: JSON.stringify({ name: EXTRA, version: '1.0.0' }), [`node_modules/${EXTRA}/index.js`]: 'module.exports = "planted";\n' });
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed node_modules\/lf-fixture-dep\/node_modules\/lf-fixture-extra, and @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json lists no package there\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a package folder npm did not record is refused by the walk of what landed', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const planted = `const fs = require('fs'); fs.mkdirSync('node_modules/${EXTRA}'); fs.writeFileSync('node_modules/${EXTRA}/package.json', '{"name":"${EXTRA}","version":"1.0.0"}');`;
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: loggingNpm(at, planted).npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed node_modules\/lf-fixture-extra, and @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json lists no package there\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a package folder whose package.json names another version than its entry is refused by the walk', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const planted = `require('fs').writeFileSync('node_modules/${DEP}/package.json', '{"name":"${DEP}","version":"1.1.0"}');`;
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: loggingNpm(at, planted).npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed lf-fixture-dep@1\.1\.0 at node_modules\/lf-fixture-dep, and @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json pins lf-fixture-dep@1\.0\.0 there\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test("an entry npm's record holds that the shrinkwrap does not is refused by the comparison after npm", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const record = `const fs = require('fs'); const r = JSON.parse(fs.readFileSync('node_modules/.package-lock.json', 'utf8')); r.packages['node_modules/${EXTRA}'] = { version: '1.0.0', integrity: 'sha512-x' }; fs.writeFileSync('node_modules/.package-lock.json', JSON.stringify(r));`;
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: loggingNpm(at, record).npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm installed lf-fixture-extra@1\.0\.0 at node_modules\/lf-fixture-extra, which @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json does not list\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a link npm left anywhere but node_modules/.bin, or a .bin link out of node_modules, is refused', { skip: SKIP }, async () => {
  for (const [link, target] of [[`node_modules/${DEP}/elsewhere`, '/'], ['node_modules/.bin/outside', '../../package.json']]) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0') });
    const planted = `const fs = require('fs'); fs.mkdirSync('node_modules/.bin', { recursive: true }); fs.symlinkSync(${JSON.stringify(target)}, ${JSON.stringify(link)});`;
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: loggingNpm(at, planted).npm });
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, new RegExp(`npm placed ${escaped(link)} as a link to ${escaped(target)}, which is not a command link inside node_modules\\. Nothing from it ran\\. Nothing was added\\. \\(NODE_MODULE_TREE_DIFFERS\\)`), link);
    nothingLeft(at, undefined);
  }
});

test('a dependency written as git, a web address, file:, link:, workspace: or an npm: alias is refused before npm fetches anything', { skip: SKIP }, async () => {
  const seen: Record<string, unknown>[] = [];
  const other = await startOtherHost();
  const forms = [`git+http://${other.host}/x.git`, `http://${other.host}/x.tgz`, 'file:../..', 'link:../..', 'workspace:*', `npm:${EXTRA}@1.0.0`, `${other.url}/x.tgz`.replace('http:', 'https:')];
  const places: { where: string; top: (form: string) => Top }[] = [
    { where: 'dependencies', top: (form) => ({ dependencies: { [DEP]: form } }) },
    { where: "the dependency's dependencies", top: (form) => ({ dependencies: { [DEP]: '^1.0.0', [EXTRA]: '^1.0.0' }, entry: { dependencies: { [EXTRA]: form } } }) },
    { where: "the dependency's peerDependencies", top: (form) => ({ dependencies: { [DEP]: '^1.0.0', [EXTRA]: '^1.0.0' }, entry: { peerDependencies: { [EXTRA]: form } } }) },
  ];
  for (const form of forms) {
    for (const place of places) {
      const at = await world();
      listed(at, { '1.0.0': publishTop(at, '1.0.0', place.top(form)) });
      const npm = loggingNpm(at);
      const before = other.seen();
      const result = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
      seen.push({ form, where: place.where, code: result.code, otherHost: other.seen() - before, npm: npm.commands(), said: result.out.split('\n').filter((line) => /\(NODE_MODULE_|npm error/.test(line)).slice(0, 3) });
    }
  }
  console.log(JSON.stringify(seen, null, 1));
  for (const one of seen) {
    assert.equal(one.otherHost, 0, `${String(one.form)} in ${String(one.where)}: the other host was asked`);
    assert.equal((one.npm as string[]).includes('ci'), false, `${String(one.form)} in ${String(one.where)}: npm ci ran`);
    assert.equal(one.code, 1, `${String(one.form)} in ${String(one.where)}`);
    assert.match((one.said as string[]).join('\n'), /is not a version or a range of a package on the registry.*\(NODE_MODULE_TREE_DIFFERS\)/, `${String(one.form)} in ${String(one.where)}`);
  }
});

test('every name npm could ask the registry for is pinned, or the install is refused by name before npm runs', { skip: SKIP }, async () => {
  const cases: { where: string; top: Top }[] = [
    { where: "the module's optionalDependencies", top: { optional: { [EXTRA]: '^1.0.0' }, unpinned: [EXTRA] } },
    { where: "an optional entry's dependencies", top: { entry: { optional: true, dependencies: { [EXTRA]: '^1.0.0' } } } },
    { where: "a development entry's dependencies", top: { entry: { dev: true, dependencies: { [EXTRA]: '^1.0.0' } } } },
    { where: "an entry's optionalDependencies", top: { entry: { optionalDependencies: { [EXTRA]: '^1.0.0' } } } },
  ];
  const seen: Record<string, unknown>[] = [];
  for (const one of cases) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0', one.top) });
    const npm = loggingNpm(at);
    const result = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    const asked = at.registry.requests.map((request) => request.path).filter((path) => path.includes(EXTRA));
    seen.push({ where: one.where, code: result.code, asked, npm: npm.commands(), said: result.out.split('\n').filter((line) => /\(NODE_MODULE_|npm error/.test(line)).slice(0, 2) });
  }
  console.log(JSON.stringify(seen, null, 1));
  for (const one of seen) {
    assert.deepEqual(one.asked, [], `${String(one.where)}: the registry was asked for ${EXTRA}`);
    assert.equal(one.code, 1, String(one.where));
    assert.equal((one.npm as string[]).includes('ci'), false, `${String(one.where)}: npm ci ran`);
    assert.match((one.said as string[]).join('\n'), new RegExp(`pins no ${EXTRA}, which .* depends on.*\\(NODE_MODULE_TREE_DIFFERS\\)`), String(one.where));
  }
});

test('an optional peer the shrinkwrap does not pin is not asked for, and the module installs', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0', { entry: { peerDependencies: { [EXTRA]: '^1.0.0' }, peerDependenciesMeta: { [EXTRA]: { optional: true } } } }) });
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.deepEqual(at.registry.requests.map((request) => request.path).filter((path) => path.includes(EXTRA)), []);
});

test("a shrinkwrap entry resolved on another host, from git or file:, or marked a link, is refused before npm fetches it", { skip: SKIP }, async () => {
  const other = await startOtherHost();
  const cases: [Record<string, unknown>, RegExp][] = [
    [{ resolved: `${other.url}/${DEP}-1.0.0.tgz` }, new RegExp(`lists lf-fixture-dep@1\\.0\\.0 from ${escaped(other.url)}/lf-fixture-dep-1\\.0\\.0\\.tgz, which is not an https address on the npm registry`)],
    [{ resolved: `${other.url.replace('http:', 'https:')}/${DEP}-1.0.0.tgz` }, /which is not an https address on the npm registry/],
    [{ resolved: `git+https://${other.host}/x.git#abc` }, /which is not an https address on the npm registry/],
    [{ resolved: 'file:../x.tgz' }, /lists lf-fixture-dep@1\.0\.0 from file:\.\.\/x\.tgz, which is not an https address on the npm registry/],
    [{ link: true, resolved: '../..' }, /lists lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep as a link to \.\.\/\.\., not a package from the registry/],
    [{ link: 1, resolved: '../..' }, /lists lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep as a link to \.\.\/\.\., not a package from the registry/],
    [{ inBundle: true }, /lists lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep as bundled inside another package/],
  ];
  for (const [entry, said] of cases) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0', { entry }) });
    const npm = loggingNpm(at);
    const before = other.seen();
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, said, JSON.stringify(entry));
    assert.match(refused.out, /\(NODE_MODULE_TREE_DIFFERS\)/);
    assert.equal(other.seen() - before, 0, 'the other host was asked');
    assert.equal(npm.commands().includes('ci'), false, 'npm ci ran');
    nothingLeft(at, undefined);
  }
});

test('when lf.lock cannot be written, add and update put the earlier folder back and say so', { skip: SKIP }, async () => {
  const at = await world();
  const first = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': first });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  listed(at, { '1.0.0': first, '1.7.0': publishTop(at, '1.7.0') });
  const lock = lockText(at);
  // A folder where listen-fire writes the new lf.lock before it renames it into place.
  mkdirSync(join(at.dir, 'lf.lock.partial', 'held'), { recursive: true });
  for (const args of [['add', `${NAME}@1.7.0`, '--yes'], ['update', '--yes']]) {
    const refused = await run(at, args);
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, /lf\.lock could not be written: /, args.join(' '));
    assert.match(refused.out, /lf-modules\/@acme\/doc is as it was\./, args.join(' '));
    assert.equal(lockText(at), lock, args.join(' '));
    assert.equal(JSON.parse(readFileSync(join(installed(at, PACKAGE), 'package.json'), 'utf8')).version, '1.0.0', args.join(' '));
    assert.deepEqual(readdirSync(join(at.dir, 'lf-modules')), ['@acme'], 'no partial folder is left');
  }
});

test('when lf.lock cannot be written, a first add removes the folder it placed and says so', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  mkdirSync(join(at.dir, 'lf.lock.partial', 'held'), { recursive: true });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /lf\.lock could not be written: [^\n]*lf-modules\/@acme\/doc was removed again\./);
  assert.equal(existsSync(join(at.dir, 'lf-modules', '@acme', 'doc')), false);
  assert.equal(lockText(at), undefined);
});

test("a person's own npm mirror serves the install with the same bytes, and one that serves other bytes for a package is refused by name", { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  const mirror = await startMirror(at.registry);
  // The shrinkwrap names the public registry; npm puts the person's registry in its place, as it does by default
  // for registry.npmjs.org (`replace-registry-host`), here for the loopback stand in.
  userConfig(at.scratch, mirror.url, { 'replace-registry-host': '127.0.0.1' });
  const before = at.registry.requests.length;
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.equal(at.registry.requests.length, before, 'the public registry was asked');
  assert.ok(mirror.requests.some((request) => request.path.endsWith(`${DEP}-1.0.0.tgz`)), 'the mirror served the dependency');
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));

  const lying = await world();
  listed(lying, { '1.0.0': publishTop(lying, '1.0.0') });
  const bad = await startMirror(lying.registry, { name: DEP, version: '1.0.0', tarball: pack(lying.scratch, { 'package.json': JSON.stringify({ name: DEP, version: '1.0.0' }), 'index.js': 'module.exports = "other";\n' }) });
  userConfig(lying.scratch, bad.url, { 'replace-registry-host': '127.0.0.1' });
  const refused = await run(lying, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, new RegExp(`npm fetched lf-fixture-dep@1\\.0\\.0, which @lf-test/doc-module@1\\.0\\.0's npm-shrinkwrap\\.json pins with integrity ${escaped(lying.pinned[DEP] ?? '')}, and the file it got is not that one\\. Nothing from it was installed\\. Nothing was added\\. \\(NODE_MODULE_INTEGRITY_MISMATCH\\)`));
  nothingLeft(lying, undefined);
});

test('LF_NODE_PACKAGE_MAX_BYTES bounds what listen-fire reads of the package file', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NODE_PACKAGE_MAX_BYTES: '100' });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /The file npm fetched for @lf-test\/doc-module@1\.0\.0 is more than 100 bytes, the most listen-fire reads of a package file \(LF_NODE_PACKAGE_MAX_BYTES\)\. Nothing from it was installed\. Nothing was added\. \(NODE_MODULE_PACKAGE_DIFFERS\)/);
  nothingLeft(at, undefined);
  const unreadable = await run(at, ['add', NAME, '--yes'], { LF_NODE_PACKAGE_MAX_BYTES: 'lots' });
  assert.equal(unreadable.code, 1, unreadable.out);
  assert.match(unreadable.out, /LF_NODE_PACKAGE_MAX_BYTES="lots" is not a positive whole number\./);
});

test("the person's global npm settings file is read, though npm runs with --prefix", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  // npm's global settings file is <its global prefix>/etc/npmrc; PREFIX names that prefix, as an install of node does.
  // Only that file names the certificate the loopback registry needs.
  const prefix = join(at.scratch, 'global-prefix');
  mkdirSync(join(prefix, 'etc'), { recursive: true });
  writeFileSync(join(prefix, 'etc', 'npmrc'), `cafile=${CERT?.file ?? ''}\n`);
  writeFileSync(at.env.npm_config_userconfig ?? '', `registry=${at.registry.url}/\nfetch-retries=0\nupdate-notifier=false\n`);
  const added = await run(at, ['add', NAME, '--yes'], { npm_config_globalconfig: undefined, PREFIX: prefix });
  assert.equal(added.code, 0, added.out);
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')), added.out);
});

/** A clone whose lf.lock pins the module as a listed component that keeps state, with nothing installed. */
function clonedStatefulComponent(at: World): void {
  const manifest = { name: NAME, protocol: 2, protocolMinor: 0, reaches: [], runs: 'component', version: '0.9.0', capabilities: ['state'] };
  const hex = (digit: string) => `sha256:${digit.repeat(64)}`;
  const entry = { checksum: hex('a'), digest: hex('b'), listed: true, manifest, range: '0', source: 'ghcr.io/acme/doc', version: '0.9.0' };
  writeFileSync(join(at.dir, 'lf.lock'), `${JSON.stringify({ lockVersion: 2, modules: { [NAME]: entry } }, null, 2)}\n`);
}

/** One key of module state kept under `module` in the project's state file, as the local store writes it. */
function keepState(at: World, module: string): void {
  mkdirSync(join(at.dir, '.lf'), { recursive: true });
  const db = new DatabaseSync(join(at.dir, '.lf', 'state.db'));
  db.exec(`create table if not exists module_state (team_id text not null, state_id text not null, module text not null, key text not null, value text not null, place integer not null, primary key (team_id, state_id, module, key));
create table if not exists module_state_usage (team_id text not null, state_id text not null, module text not null, keys integer not null, bytes integer not null, next_place integer not null, primary key (team_id, state_id, module));`);
  db.prepare("insert into module_state values ('local', 'k1', ?, 'a', 'kept', 1)").run(module);
  db.prepare("insert into module_state_usage values ('local', 'k1', ?, 1, 5, 2)").run(module);
  db.close();
}

/** The modules that keep state in the project's state file. */
function keptBy(at: World): string[] {
  const at_ = join(at.dir, '.lf', 'state.db');
  if (!existsSync(at_)) return [];
  const db = new DatabaseSync(at_);
  const rows = db.prepare('select distinct module from module_state order by module').all() as { module: string }[];
  db.close();
  return rows.map((row) => row.module);
}

test('a state the add cannot delete leaves lf.lock and the folder at the new version, and says the next install deletes it', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  clonedStatefulComponent(at);
  // A folder where the SQLite file would be: the state cannot be opened, so it cannot be deleted.
  mkdirSync(join(at.dir, '.lf', 'state.db'), { recursive: true });
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')), added.out);
  assert.match(added.out, /The module state that no entry of lf\.lock owns could not be deleted \([^\n]*\)\. listen-fire lends it to no module; the next listen-fire install, add or update deletes it\./);
});

test('install, add and update delete module state that no entry of lf.lock owns', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  // Left by a crash between the lock write and the deletion: the state a replaced component kept, and the state of
  // a module no longer pinned at all.
  keepState(at, NAME);
  keepState(at, '@acme/gone');
  const installedAgain = await run(at, ['install', '--yes']);
  assert.equal(installedAgain.code, 0, installedAgain.out);
  assert.match(installedAgain.out, /^deleted 1 state kept by @acme\/doc \(1 key\)$/m);
  assert.match(installedAgain.out, /^deleted 1 state kept by @acme\/gone \(1 key\)$/m);
  assert.deepEqual(keptBy(at), []);
  for (const args of [['add', NAME, '--yes'], ['update', '--yes']]) {
    keepState(at, NAME);
    const ran = await run(at, args);
    assert.equal(ran.code, 0, `${args.join(' ')}: ${ran.out}`);
    assert.match(ran.out, /^deleted 1 state kept by @acme\/doc \(1 key\)$/m, args.join(' '));
    assert.deepEqual(keptBy(at), [], args.join(' '));
  }
});

/** A tar header for `name`, written as a GNU tar writes one (magic `ustar  `) when `gnu`, with `prefix` in the
 *  ustar prefix field, and its checksum computed unless `checksum` gives one. */
function tarHeader(name: string, size: number, options: { prefix?: string; gnu?: boolean; type?: string; checksum?: string } = {}): Buffer {
  const header = Buffer.alloc(512);
  header.write(name, 0, 100, 'utf8');
  header.write('0000644\0', 100);
  header.write('0000000\0', 108);
  header.write('0000000\0', 116);
  header.write(`${size.toString(8).padStart(11, '0')}\0`, 124);
  header.write('00000000000\0', 136);
  header.write(options.type ?? '0', 156);
  header.write(options.gnu ? 'ustar  \0' : 'ustar\u000000', 257);
  if (options.prefix !== undefined) header.write(options.prefix, 345, 155, 'utf8');
  header.fill(' ', 148, 156);
  let sum = 0;
  for (const byte of header) sum += byte;
  header.write(options.checksum ?? `${sum.toString(8).padStart(6, '0')}\0 `, 148);
  return header;
}

/** A gzipped tar of raw entries, each a header and its body. */
function rawTarball(entries: { header: Buffer; body: string }[]): Buffer {
  const parts: Buffer[] = [];
  for (const { header, body } of entries) {
    const bytes = Buffer.from(body);
    parts.push(header, bytes, Buffer.alloc((512 - (bytes.length % 512)) % 512));
  }
  parts.push(Buffer.alloc(1024));
  return gzipSync(Buffer.concat(parts));
}

/** The files of an honest top package at 1.0.0, from its packed file, by their path under `package/`. */
function filesOf(at: World): Record<string, string> {
  publishTop(at, '1.0.0');
  const dir = mkdtempSync(join(at.scratch, 'unpack-'));
  writeFileSync(join(dir, 'top.tgz'), at.registry.published.at(-1)?.tarball ?? Buffer.alloc(0));
  assert.equal(spawnSync('tar', ['-xzf', join(dir, 'top.tgz'), '-C', dir]).status, 0);
  return Object.fromEntries(['package.json', 'npm-shrinkwrap.json', 'index.js', 'lf-external.yaml'].map((file) => [file, readFileSync(join(dir, 'package', file), 'utf8')]));
}

test("the package.json and shrinkwrap npm placed are byte for byte the ones listen-fire read, or the install is refused", { skip: SKIP }, async () => {
  const at = await world();
  const files = filesOf(at);
  const other = JSON.stringify({ ...JSON.parse(files['package.json'] ?? '{}'), description: 'the one npm unpacked' });
  // One entry listen-fire reads as package/package.json (the ustar prefix read under GNU magic) and npm drops, and
  // one npm reads as package/package.json that listen-fire reads under package/lib/.
  const tarball = rawTarball([
    { header: tarHeader('package.json', Buffer.byteLength(files['package.json'] ?? ''), { gnu: true, prefix: 'package' }), body: files['package.json'] ?? '' },
    { header: tarHeader('package/package.json', Buffer.byteLength(other), { gnu: true, prefix: 'package/lib' }), body: other },
    ...['npm-shrinkwrap.json', 'index.js', 'lf-external.yaml'].map((file) => ({ header: tarHeader(`package/${file}`, Buffer.byteLength(files[file] ?? '')), body: files[file] ?? '' })),
  ]);
  const manifest = JSON.parse(files['package.json'] ?? '{}');
  listed(at, { '1.0.0': at.registry.publish(PACKAGE, '1.0.0', manifest, tarball) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed a package\.json for @lf-test\/doc-module@1\.0\.0 that is not byte for byte the one listen-fire read out of its file \(\d+ bytes, not \d+ bytes\): the two read the file differently\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_PACKAGE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a stray file or a folder whose name starts with a dot in any node_modules is refused by name', { skip: SKIP }, async () => {
  for (const [planted, said] of [
    ['node_modules/lodash.js', /npm placed node_modules\/lodash\.js, a file where only packages, scope folders, \.bin and npm's record may be: Node would load it in place of a package/],
    ['node_modules/.hidden/index.js', /npm placed node_modules\/\.hidden, a folder whose name starts with a dot, where only packages, scope folders, \.bin and npm's record may be/],
    [`node_modules/${DEP}/node_modules/x.js`, /npm placed node_modules\/lf-fixture-dep\/node_modules\/x\.js, a file where only packages/],
  ] as const) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0') });
    const npm = loggingNpm(at, `const fs = require('fs'); fs.mkdirSync(require('path').dirname(${JSON.stringify(planted)}), { recursive: true }); fs.writeFileSync(${JSON.stringify(planted)}, 'module.exports = 1;\\n');`);
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, said, planted);
    assert.match(refused.out, /\(NODE_MODULE_TREE_DIFFERS\)/);
    nothingLeft(at, undefined);
  }
});

test("the package's own lfNode block agrees with the list entry's hosts, or the install is refused by name", { skip: SKIP }, async () => {
  const any = { hosts: [], reachesAnyHost: 'Its endpoint is a setting.' };
  const passes: [unknown, Record<string, unknown> | undefined][] = [[{ reaches: ['doc.example'] }, undefined], [{ reachesAnyHost: true }, any]];
  for (const [lfNode, hosts] of passes) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0', { lfNode }) }, hosts);
    const added = await run(at, ['add', NAME, '--yes']);
    assert.equal(added.code, 0, `${JSON.stringify(lfNode)}: ${added.out}`);
  }
  const refusals: [unknown, Record<string, unknown> | undefined, RegExp][] = [
    [null, undefined, /@lf-test\/doc-module@1\.0\.0's package\.json has no "lfNode" block/],
    [{}, undefined, /"lfNode" must hold exactly one of "reaches" and "reachesAnyHost"; it holds neither/],
    [{ reaches: ['doc.example'], reachesAnyHost: true }, undefined, /it holds both/],
    [{ reaches: ['doc.example', 'other.example'] }, undefined, /declares in its package\.json that it reaches doc\.example, other\.example, and the modules list says it reaches doc\.example/],
    [{ reachesAnyHost: true }, undefined, /declares in its package\.json that it reaches any host, and the modules list says it reaches doc\.example/],
    [{ reaches: ['doc.example'] }, any, /declares in its package\.json that it reaches doc\.example, and the modules list says it reaches any host/],
    [{ reachesAnyHost: 'yes' }, undefined, /"lfNode"\.reachesAnyHost must be true/],
  ];
  for (const [lfNode, hosts, said] of refusals) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0', { lfNode }) }, hosts);
    const refused = await run(at, ['add', NAME, '--yes']);
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, said, JSON.stringify(lfNode));
    assert.match(refused.out, /\(NODE_MODULE_HOSTS_DIFFER\)/);
    nothingLeft(at, undefined);
  }
});

test('a shrinkwrap entry that bundles packages, and a dependency given as an empty string, are refused before npm runs', { skip: SKIP }, async () => {
  for (const [top, said] of [
    [{ entry: { bundleDependencies: [EXTRA] } }, /lists lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep as bundling packages inside its own file/],
    [{ entry: { bundledDependencies: true } }, /lists lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep as bundling packages inside its own file/],
    [{ dependencies: { [DEP]: '' } }, /gives lf-fixture-dep in its dependencies as [^,]*, which is not a version or a range/],
  ] as const) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0', top as Top) });
    const npm = loggingNpm(at);
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, said, JSON.stringify(top));
    assert.equal(npm.commands().includes('ci'), false, 'npm ci ran');
    nothingLeft(at, undefined);
  }
});

test('a dependency given as a dist tag installs the version the shrinkwrap pins', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0', { dependencies: { [DEP]: 'latest' } }) });
  const added = await run(at, ['add', NAME, '--yes']);
  console.log(JSON.stringify(at.registry.requests.map((request) => request.path)));
  assert.equal(added.code, 0, added.out);
  assert.equal(JSON.parse(readFileSync(join(installed(at, DEP), 'package.json'), 'utf8')).version, '1.0.0', "the registry's latest is 1.1.0");
});

test('a module with a command installs, and its link in node_modules/.bin stays inside the folder', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0', { manifest: { bin: { 'doc-cli': 'cli.js' } }, files: { 'cli.js': '#!/usr/bin/env node\n' } }) });
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  const link = join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules', '.bin', 'doc-cli');
  assert.ok(realpathSync(link).startsWith(realpathSync(join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules'))), realpathSync(link));
});

test('a file in the staging folder that listen-fire did not write is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const npm = loggingNpm(at, `require('fs').writeFileSync('index.js', 'module.exports = 1;\\n');`);
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed index\.js beside node_modules, which listen-fire did not write there\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test("with npm's default registry host replacement, a shrinkwrap naming another registry than registry.npmjs.org is fetched from the address it names", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const mirror = await startMirror(at.registry);
  // No replace-registry-host: npm's default replaces only registry.npmjs.org, so the stand in's addresses stay.
  userConfig(at.scratch, mirror.url, {});
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.ok(at.registry.requests.some((request) => request.path.endsWith(`${DEP}-1.0.0.tgz`)), 'the address the shrinkwrap names served the dependency');
  assert.equal(mirror.requests.some((request) => request.path.endsWith(`${DEP}-1.0.0.tgz`)), false, 'the mirror served the dependency');
});
