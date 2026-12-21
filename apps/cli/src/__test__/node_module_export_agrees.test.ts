// The export's install check (scripts/module-export/install-matches-shrinkwrap.mjs) says it installs a packed Node
// module the way `listen-fire add` does. Here both run on the same packed file, served by one npm registry stand in
// on loopback, and are held to agree: on a package one accepts, the other installs it, and the two installed trees hold
// the same packages at the same versions in the same places; on a package one refuses, the other refuses it too.
//
// Proven with the tool copy target/debug/lf-joined6 (built at f63fae2122), `--yes` given so the consent question of a
// later `add` does not stop it. npm runs with a scratch HOME, cache and user config, and a request off loopback goes
// to a proxy nothing listens on. node_module_install.test.ts holds the helpers this file's registry and packer are
// cut from: that file runs its tests as it is loaded, so nothing is imported from it.

import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:https';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join, relative, resolve } from 'node:path';
import { after, test } from 'node:test';
import { pathToFileURL } from 'node:url';
import { gzipSync } from 'node:zlib';

import { lf as lfNow } from './example';
import { startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { lfBinary } from './lf_bin';

const NAME = '@acme/doc';
const PACKAGE = '@lf-test/doc-module';
const DEP = 'lf-fixture-dep';
const SCOPED = '@lf-fixture/scoped';
const PEER = 'lf-fixture-peer';
const EXTRA = 'lf-fixture-extra';
const HOSTS = ['doc.example'];
const EXPORT_CHECK = resolve(__dirname, '../../../../scripts/module-export/install-matches-shrinkwrap.mjs');

// Both tools run the `node` and `npm` on PATH, so those are the ones this file asks for.
function nodeAndNpm(): { node: string } | undefined {
  const found = spawnSync('node', ['-p', 'process.execPath + "\\n" + process.versions.node'], { encoding: 'utf8' });
  if (found.status !== 0) return undefined;
  const [node, version] = found.stdout.trim().split('\n');
  if (node === undefined || Number(version?.split('.')[0]) < 24) return undefined;
  return spawnSync('npm', ['--version'], { encoding: 'utf8' }).status === 0 ? { node } : undefined;
}

function certificate(): { key: string; cert: string; file: string } | undefined {
  const dir = mkdtempSync(join(tmpdir(), 'lf-export-agrees-cert-'));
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

/** A gzipped tar whose entries are exactly `files`, in order, each a plain file: two names a case-insensitive disk would take as one stay two. */
function rawPack(files: [string, string][]): Buffer {
  const blocks: Buffer[] = [];
  for (const [name, text] of files) {
    const body = Buffer.from(text);
    const header = Buffer.alloc(512);
    header.write(`package/${name}`, 0, 100, 'utf8');
    header.write('0000644\0', 100);
    header.write('0000000\0', 108);
    header.write('0000000\0', 116);
    header.write(`${body.length.toString(8).padStart(11, '0')}\0`, 124);
    header.write('00000000000\0', 136);
    header.write('0', 156);
    header.write('ustar\0', 257);
    header.write('00', 263);
    header.write('        ', 148);
    const sum = header.reduce((total, byte) => total + byte, 0);
    header.write(`${sum.toString(8).padStart(6, '0')}\0 `, 148);
    blocks.push(header, body, Buffer.alloc((512 - (body.length % 512)) % 512));
  }
  blocks.push(Buffer.alloc(1024));
  return gzipSync(Buffer.concat(blocks));
}

function pack(scratch: string, files: Record<string, string>): Buffer {
  const dir = mkdtempSync(join(scratch, 'pack-'));
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, 'package', path)), { recursive: true });
    writeFileSync(join(dir, 'package', path), text);
  }
  const tarball = join(dir, 'out.tgz');
  const made = spawnSync('tar', ['-czf', tarball, '-C', dir, 'package'], { encoding: 'utf8', env: { ...process.env, COPYFILE_DISABLE: '1' } });
  assert.equal(made.status, 0, made.stderr);
  return readFileSync(tarball);
}

interface Registry {
  url: string;
  publish(name: string, version: string, manifest: Record<string, unknown>, tarball: Buffer): string;
  tarballUrl(name: string, version: string): string;
}

/** An npm registry stand in on loopback over https, from memory; any other address is refused here, before npm is given it. */
async function startNpmRegistry(): Promise<Registry> {
  const packuments = new Map<string, { name: string; 'dist-tags': Record<string, string>; versions: Record<string, unknown> }>();
  const tarballs = new Map<string, Buffer>();
  const server: Server = createServer({ key: CERT?.key, cert: CERT?.cert }, (request, response) => {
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
  const url = `https://127.0.0.1:${(server.address() as AddressInfo).port}`;
  assert.equal(new URL(url).hostname, '127.0.0.1');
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
      return integrityOf(tarball);
    },
  };
}

interface World {
  dir: string;
  scratch: string;
  list: FakeModulesList;
  registry: Registry;
  /** Each dependency's 1.0.0 integrity, which an honest shrinkwrap pins. */
  pinned: Record<string, string>;
  /** What both tools run with: nothing of this machine user's npm settings, requests off loopback to a dead proxy. */
  env: Record<string, string>;
}

const DEAD_PROXY = 'http://127.0.0.1:9';

async function world(options: { depFiles?: Record<string, string> } = {}): Promise<World> {
  const scratch = mkdtempSync(join(tmpdir(), 'lf-export-agrees-'));
  const list = await startFakeModulesList();
  closing.push(() => list.close());
  const registry = await startNpmRegistry();
  const pinned: Record<string, string> = {};
  for (const name of [DEP, SCOPED, PEER, EXTRA]) {
    const manifest = { name, version: '1.0.0', main: 'index.js' };
    const extra = name === DEP ? (options.depFiles ?? {}) : {};
    pinned[name] = registry.publish(name, '1.0.0', manifest, pack(scratch, { 'package.json': JSON.stringify(manifest), 'index.js': 'module.exports = "1.0.0";\n', ...extra }));
  }
  const home = join(scratch, 'home');
  mkdirSync(home);
  const npmrc = join(scratch, 'npmrc');
  writeFileSync(npmrc, `registry=${registry.url}/\ncafile=${CERT?.file ?? ''}\nfetch-retries=0\nupdate-notifier=false\n`);
  writeFileSync(join(scratch, 'globalnpmrc'), '');
  const parent = join(scratch, 'projects');
  mkdirSync(parent);
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  const env = {
    PATH: process.env.PATH ?? '',
    HOME: home,
    NODE_NO_WARNINGS: '1',
    NODE_EXTRA_CA_CERTS: CERT?.file ?? '',
    HTTPS_PROXY: DEAD_PROXY,
    HTTP_PROXY: DEAD_PROXY,
    NO_PROXY: '127.0.0.1',
    npm_config_userconfig: npmrc,
    npm_config_globalconfig: join(scratch, 'globalnpmrc'),
    npm_config_cache: join(scratch, 'npm-cache'),
    LF_MODULES_LIST: list.base,
    LF_CACHE_DIR: join(scratch, 'lf-cache'),
    LF_NPM_PUBLIC_REGISTRY: registry.url,
  };
  return { dir: join(parent, 'proj'), scratch, list, registry, pinned, env };
}

interface FixtureOptions {
  /** Dependencies the shrinkwrap leaves out. */
  unpinned?: string[];
  /** What the module's package.json gives as its range for EXTRA. */
  extraRange?: string;
  /** A change to the shrinkwrap's packages. */
  entries?: (packages: Record<string, Record<string, unknown>>) => void;
  /** More files of the packed file, after the usual ones, in order. */
  files?: [string, string][];
}

/** The packed file of the fixture module: three dependencies (one scoped), one peer, all pinned by its shrinkwrap except what `unpinned` leaves out. */
function packFixture(at: World, options: FixtureOptions = {}): { tarball: string; integrity: string } {
  const version = '1.0.0';
  const dependencies = { [DEP]: '^1.0.0', [SCOPED]: '^1.0.0', [EXTRA]: options.extraRange ?? '^1.0.0' };
  const peers = { [PEER]: '^1.0.0' };
  const manifest = { name: PACKAGE, version, main: 'index.js', dependencies, peerDependencies: peers, engines: { node: '>=24' }, lfNode: { reaches: HOSTS } };
  const left = options.unpinned ?? [];
  const entry = (name: string, peer: boolean): Record<string, unknown> => ({ version: '1.0.0', resolved: at.registry.tarballUrl(name, '1.0.0'), integrity: at.pinned[name], ...(peer ? { peer: true } : {}) });
  const packages: Record<string, Record<string, unknown>> = { '': { name: PACKAGE, version, dependencies, peerDependencies: peers } };
  for (const name of Object.keys(dependencies)) if (!left.includes(name)) packages[`node_modules/${name}`] = entry(name, false);
  for (const name of Object.keys(peers)) if (!left.includes(name)) packages[`node_modules/${name}`] = entry(name, true);
  options.entries?.(packages);
  const bytes = rawPack([
    ['package.json', JSON.stringify(manifest)],
    ['index.js', 'module.exports = require("lf-fixture-dep");\n'],
    ['lf-external.yaml', 'name: doc\nkind: adapter\ncommand: node\nargs: [index.js]\n'],
    ['npm-shrinkwrap.json', JSON.stringify({ name: PACKAGE, version, lockfileVersion: 3, requires: true, packages })],
    ...(options.files ?? []),
  ]);
  const integrity = at.registry.publish(PACKAGE, version, manifest, bytes);
  const tarball = join(mkdtempSync(join(at.scratch, 'packed-')), 'doc-module.tgz');
  writeFileSync(tarball, bytes);
  return { tarball, integrity };
}

async function exec(command: string, args: string[], options: { cwd: string; env: Record<string, string> }): Promise<{ code: number; out: string }> {
  const child = spawn(command, args, { cwd: options.cwd, stdio: ['ignore', 'pipe', 'pipe'], env: options.env });
  let out = '';
  child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
  child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
  const code = await new Promise<number>((done) => child.on('close', (status) => done(status ?? -1)));
  return { code, out };
}

/** The export's check as a release runs it: the script on the packed file, against the registry. */
const exportCheck = (at: World, tarball: string) => exec(process.execPath, [EXPORT_CHECK, tarball, '--registry', at.registry.url], { cwd: at.scratch, env: at.env });

/** `listen-fire add`, naming the module by its list entry. */
async function listenFireAdd(at: World, integrity: string): Promise<{ code: number; out: string }> {
  at.list.put(NAME, JSON.stringify({ name: NAME, hosts: HOSTS, node: { package: PACKAGE, start: 'lf-external.yaml', versions: { '1.0.0': { integrity, engines: '>=24', packages: 5, installedBytes: 4096, installScripts: [], source: 'https://github.com/acme/doc', revision: 'abc1234' } } } }));
  return exec(lfBinary(), ['add', NAME, '--yes'], { cwd: at.dir, env: at.env });
}

/** The export's install of the packed file, kept in a folder of ours: what the check's library function places, not only its verdict. */
async function exportInstallTree(at: World, tarball: string): Promise<string> {
  const kept = mkdtempSync(join(at.scratch, 'export-install-'));
  const script = `
    import fs from 'node:fs';
    import { execFileSync } from 'node:child_process';
    const { installLikeListenFire } = await import(${JSON.stringify(pathToFileURL(EXPORT_CHECK).href)});
    const [tarball, scratch, registry] = process.argv.slice(1);
    const read = (file) => execFileSync('tar', ['-xzOf', tarball, 'package/' + file]);
    const manifest = JSON.parse(read('package.json'));
    const shrinkwrap = JSON.parse(read('npm-shrinkwrap.json'));
    const { problems } = await installLikeListenFire({ tarball, manifest, shrinkwrap, registry, scratch, read: { 'package.json': read('package.json'), 'npm-shrinkwrap.json': read('npm-shrinkwrap.json') } });
    console.log(JSON.stringify(problems));
  `;
  const ran = await exec(process.execPath, ['--input-type=module', '-e', script, tarball, kept, `${at.registry.url}/`], { cwd: at.scratch, env: at.env });
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(JSON.parse(ran.out.trim().split('\n').at(-1) ?? ''), [], 'the export check found the tree it placed to differ from its list');
  return join(kept, 'staging', 'node_modules');
}

/** Each package folder under a node_modules folder, by its place and the name and version its own package.json states. Not compared: the files inside a package, their modes, npm's own record file, the `.bin` links. */
function treeOf(modules: string): Record<string, string> {
  const found: Record<string, string> = {};
  const walk = (folder: string) => {
    for (const entry of readdirSync(folder, { withFileTypes: true })) {
      if (entry.name.startsWith('.')) continue;
      const here = join(folder, entry.name);
      if (entry.name.startsWith('@')) {
        walk(here);
        continue;
      }
      const manifestAt = join(here, 'package.json');
      if (!existsSync(manifestAt)) continue;
      const own: { name: string; version: string } = JSON.parse(readFileSync(manifestAt, 'utf8'));
      found[relative(modules, here)] = `${own.name}@${own.version}`;
      if (existsSync(join(here, 'node_modules'))) {
        for (const [place, label] of Object.entries(treeOf(join(here, 'node_modules')))) found[join(relative(modules, here), 'node_modules', place)] = label;
      }
    }
  };
  walk(modules);
  return found;
}

test('the export check passes a packed Node module and listen-fire add installs the same packages in the same places', { skip: SKIP }, async () => {
  const at = await world();
  const { tarball, integrity } = packFixture(at);

  const checked = await exportCheck(at, tarball);
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, /the install listen-fire add does placed exactly the 4 packages its npm-shrinkwrap\.json lists and the package itself/);

  const added = await listenFireAdd(at, integrity);
  assert.equal(added.code, 0, added.out);

  const exportTree = treeOf(await exportInstallTree(at, tarball));
  const toolTree = treeOf(join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules'));
  assert.deepEqual(Object.keys(toolTree).sort(), [PACKAGE, DEP, SCOPED, PEER, EXTRA].sort(), 'the tool placed the package and the five pinned ones');
  assert.deepEqual(toolTree, exportTree);
  assert.equal(toolTree[SCOPED], `${SCOPED}@1.0.0`);
  assert.equal(toolTree[PEER], `${PEER}@1.0.0`);
});

test('a packed file the export check refuses for a dependency the list does not pin is refused by listen-fire add too', { skip: SKIP }, async () => {
  const at = await world();
  const { tarball, integrity } = packFixture(at, { unpinned: [EXTRA] });

  const checked = await exportCheck(at, tarball);
  assert.equal(checked.code, 1, checked.out);
  assert.match(checked.out, /pins no lf-fixture-extra, which @lf-test\/doc-module depends on/);

  const added = await listenFireAdd(at, integrity);
  assert.equal(added.code, 1, added.out);
  assert.match(added.out, /pins no lf-fixture-extra, which @lf-test\/doc-module depends on/);
  assert.match(added.out, /\(NODE_MODULE_TREE_DIFFERS\)/);
  assert.equal(existsSync(join(at.dir, 'lf-modules', '@acme')), false, 'nothing was placed');
});

// Packed files `listen-fire add` refuses at f63fae2122 (node_install.rs: files_in, pinned_tree, every_dependency_from_the_registry,
// compare_disk), each refused by the export's check too. Not here: a .bin link that lands on node_modules itself, which npm does not make
// (it reads a package's bin paths inside the package), so only the checks' own disk tests reach it.
const REFUSED_BY_BOTH: { what: string; world?: { depFiles: Record<string, string> }; fixture: FixtureOptions; exportSays: RegExp; toolSays: RegExp }[] = [
  {
    what: 'two names in the packed file that differ only by case',
    fixture: { files: [['INDEX.js', 'module.exports = 2;\n']] },
    exportSays: /holds "package\/INDEX\.js" twice, or with another of the same name but for case/,
    toolSays: /holds .*package\/INDEX\.js.* twice, or with another of the same name but for case/,
  },
  {
    what: 'a node_modules folder inside the packed file',
    fixture: { files: [['lib/node_modules/lf-fixture-sneak/index.js', 'module.exports = 3;\n']] },
    exportSays: /holds "package\/lib\/node_modules\/lf-fixture-sneak\/index\.js", inside a node_modules folder/,
    toolSays: /holds .*package\/lib\/node_modules\/lf-fixture-sneak\/index\.js.*, inside a node_modules folder/,
  },
  {
    what: "a node_modules folder deeper than a dependency's top",
    world: { depFiles: { 'lib/node_modules/lf-fixture-sneak/package.json': JSON.stringify({ name: 'lf-fixture-sneak', version: '1.0.0' }), 'lib/node_modules/lf-fixture-sneak/index.js': 'module.exports = 4;\n' } },
    fixture: {},
    exportSays: /one package more: the disk holds lf-fixture-sneak@1\.0\.0 at node_modules\/lf-fixture-dep\/lib\/node_modules\/lf-fixture-sneak/,
    toolSays: /npm placed .*node_modules\/lf-fixture-dep\/lib\/node_modules\/lf-fixture-sneak.*lists no package there/,
  },
  {
    what: 'an npm alias in the list',
    fixture: { entries: (packages) => void (packages[`node_modules/${EXTRA}`] = { ...packages[`node_modules/${EXTRA}`], name: DEP }) },
    exportSays: /under the name "lf-fixture-dep": an npm alias names another package than its place/,
    toolSays: /under the name .*lf-fixture-dep.*: an npm alias names another package than its place/,
  },
  {
    what: 'an entry of the list marked inBundle',
    fixture: { entries: (packages) => void (packages[`node_modules/${EXTRA}`] = { ...packages[`node_modules/${EXTRA}`], inBundle: true }) },
    exportSays: /lists lf-fixture-extra@1\.0\.0 at node_modules\/lf-fixture-extra as bundled inside another package/,
    toolSays: /lists lf-fixture-extra@.*1\.0\.0.* at node_modules\/lf-fixture-extra as bundled inside another package/,
  },
  {
    what: 'a git range',
    fixture: { extraRange: 'git+https://127.0.0.1:9/extra.git' },
    exportSays: /gives "lf-fixture-extra" in its dependencies as "git\+https:\/\/127\.0\.0\.1:9\/extra\.git", which is not a version or a range of a package on the registry/,
    toolSays: /gives .*lf-fixture-extra.* in its dependencies as .*git\+https:\/\/127\.0\.0\.1:9\/extra\.git.*, which is not a version or a range of a package on the registry/,
  },
  {
    what: 'a web address range',
    fixture: { extraRange: 'https://127.0.0.1:9/extra.tgz' },
    exportSays: /gives "lf-fixture-extra" in its dependencies as "https:\/\/127\.0\.0\.1:9\/extra\.tgz", which is not a version or a range of a package on the registry/,
    toolSays: /gives .*lf-fixture-extra.* in its dependencies as .*https:\/\/127\.0\.0\.1:9\/extra\.tgz.*, which is not a version or a range of a package on the registry/,
  },
];

for (const { what, world: worldOptions, fixture, exportSays, toolSays } of REFUSED_BY_BOTH) {
  test(`a packed file with ${what} is refused by the export check and by listen-fire add`, { skip: SKIP }, async () => {
    const at = await world(worldOptions);
    const { tarball, integrity } = packFixture(at, fixture);

    const checked = await exportCheck(at, tarball);
    assert.equal(checked.code, 1, checked.out);
    assert.match(checked.out, exportSays);

    const added = await listenFireAdd(at, integrity);
    assert.equal(added.code, 1, added.out);
    assert.match(added.out, toolSays);
    assert.equal(existsSync(join(at.dir, 'lf-modules', '@acme')), false, 'nothing was placed');
  });
}
