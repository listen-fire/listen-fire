// The export's install check (scripts/module-export/install-matches-shrinkwrap.mjs) says it installs a packed Node
// module the way `listen-fire add` does. Here both run on the same packed file, served by one npm registry stand in
// on loopback, and are held to agree: on a package one accepts, the other installs it, and the two installed trees hold
// the same packages at the same versions in the same places; on a package one refuses, the other refuses it too.
//
// The module fills the ocr role, and a package the export accepts is also started by the host (`connect`); a package
// whose install entry a start refuses is installed by `add` and refused by `connect`, and refused by the export.
//
// Proven with the tool copy target/debug/lf-joined8 (built at 56f9e6d6f5), `--yes` given so the consent question of
// `add` does not stop it. npm runs with a scratch HOME, cache and user config, and a request off loopback goes to a
// proxy nothing listens on; the tool's install records go to the test's scratch folder (LF_INSTALL_RECORDS_DIR). node_module_install.test.ts holds the helpers this file's registry and packer are
// cut from: that file runs its tests as it is loaded, so nothing is imported from it.

import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, readlinkSync, writeFileSync } from 'node:fs';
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
/** Published for Windows only (`os: ["win32"]`): npm places it nowhere else, and the list still pins it. */
const OTHER_OS = 'lf-fixture-win32-only';
/** Never published: a name only an unpinned dependency gives. */
const OPTIONAL = 'lf-fixture-optional';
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

/**
 * A gzipped tar whose entries are exactly `files`, in order, each a plain file: two names a case-insensitive disk would take as one stay two.
 * Each header is written as `npm pack` writes one (the only forms the export's strict reader accepts): mode `000644 \0`, user and group id
 * eight NUL bytes, size and time ten octal digits, a space and a NUL, npm's fixed time, the device numbers `000000 \0`.
 */
function rawPack(files: [string, string][]): Buffer {
  const blocks: Buffer[] = [];
  for (const [name, text] of files) {
    const body = Buffer.from(text);
    const header = Buffer.alloc(512);
    header.write(`package/${name}`, 0, 100, 'utf8');
    header.write('000644 \0', 100);
    header.write(`${body.length.toString(8).padStart(10, '0')} \0`, 124);
    header.write(`${(499162500).toString(8).padStart(10, '0')} \0`, 136);
    header.write('0', 156);
    header.write('ustar\0', 257);
    header.write('00', 263);
    header.write('000000 \0', 329);
    header.write('000000 \0', 337);
    header.fill(0x20, 148, 156);
    const sum = header.reduce((total, byte) => total + byte, 0);
    header.write(`${sum.toString(8).padStart(6, '0')} \0`, 148, 'latin1');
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

interface WorldOptions {
  /** More files of DEP's packed file. */
  depFiles?: Record<string, string>;
  /** Scripts in DEP's own package.json. */
  depScripts?: Record<string, string>;
}

async function world(options: WorldOptions = {}): Promise<World> {
  const scratch = mkdtempSync(join(tmpdir(), 'lf-export-agrees-'));
  const list = await startFakeModulesList();
  closing.push(() => list.close());
  const registry = await startNpmRegistry();
  const pinned: Record<string, string> = {};
  for (const name of [DEP, SCOPED, PEER, EXTRA, OTHER_OS]) {
    const manifest = { name, version: '1.0.0', main: 'index.js', ...(name === DEP && options.depScripts !== undefined ? { scripts: options.depScripts } : {}), ...(name === OTHER_OS ? { os: ['win32'] } : {}) };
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
    // The tool records each install it made; the record goes in this scratch folder, never the real user's.
    LF_INSTALL_RECORDS_DIR: join(scratch, 'install-records'),
  };
  return { dir: join(parent, 'proj'), scratch, list, registry, pinned, env };
}

interface FixtureOptions {
  /** Dependencies the shrinkwrap leaves out. */
  unpinned?: string[];
  /** What the module's package.json gives as its range for EXTRA. */
  extraRange?: string;
  /** A change to the module's package.json, made before it is packed and published. */
  manifest?: (manifest: Record<string, unknown>) => void;
  /** The module's package.json as packed, in place of the manifest's JSON (the registry still serves the manifest). */
  manifestText?: string | ((manifest: Record<string, unknown>) => string);
  /** A change to the shrinkwrap's packages. */
  entries?: (packages: Record<string, Record<string, unknown>>) => void;
  /** The install entry, lf-external.yaml, in place of the one that fills the ocr role. */
  installEntry?: string;
  /** More files of the packed file, after the usual ones, in order. */
  files?: [string, string][];
}

const ROLE = 'ocr';
const WRITTEN = `${ROLE}=${NAME}`;
const FAKES = resolve(__dirname);
const TSX = require.resolve('tsx/cjs');

/** The package's install entry: it fills the ocr role, started from the start file inside the package. */
const INSTALL_ENTRY = ['name: doc', 'kind: core', `slot: ${ROLE}`, `command: [node, node_modules/${PACKAGE}/dist/serve.js]`, 'settings:', '  - { name: watermark, label: text appended to each page }', ''].join('\n');

/** The start file: it runs this repository's fake ocr module with node, the condition the fakes are written for and tsx, and ends with it. */
const START_FILE = `
const { spawn } = require('node:child_process');
const watch = require('node:path').join(__dirname, 'watch.js');
const child = spawn(process.execPath, ['--conditions=movement-engine-internals', '--require', ${JSON.stringify(TSX)}, '--require', watch, ${JSON.stringify(join(FAKES, 'ocr_module/serve.ts'))}], { stdio: 'inherit' });
child.on('exit', (code) => process.exit(code ?? 1));
`;

/** Loaded into the fake: it ends when the start file does, as listen-fire stops a module it started. */
const WATCH = `const parent = process.ppid;
setInterval(() => { if (process.ppid !== parent) process.exit(0); }, 200).unref();
`;

/** The packed file of the fixture module: three dependencies (one scoped), one peer, all pinned by its shrinkwrap except what `unpinned` leaves out. */
function packFixture(at: World, options: FixtureOptions = {}): { tarball: string; integrity: string } {
  const version = '1.0.0';
  const dependencies = { [DEP]: '^1.0.0', [SCOPED]: '^1.0.0', [EXTRA]: options.extraRange ?? '^1.0.0' };
  const peers = { [PEER]: '^1.0.0' };
  const manifest: Record<string, unknown> = { name: PACKAGE, version, main: 'index.js', dependencies, peerDependencies: peers, engines: { node: '>=24' }, lfNode: { reaches: HOSTS } };
  options.manifest?.(manifest);
  const left = options.unpinned ?? [];
  const entry = (name: string, peer: boolean): Record<string, unknown> => ({ version: '1.0.0', resolved: at.registry.tarballUrl(name, '1.0.0'), integrity: at.pinned[name], ...(peer ? { peer: true } : {}) });
  const packages: Record<string, Record<string, unknown>> = { '': { name: PACKAGE, version, dependencies, peerDependencies: peers } };
  for (const name of Object.keys(dependencies)) if (!left.includes(name)) packages[`node_modules/${name}`] = entry(name, false);
  for (const name of Object.keys(peers)) if (!left.includes(name)) packages[`node_modules/${name}`] = entry(name, true);
  options.entries?.(packages);
  const bytes = rawPack([
    ['package.json', typeof options.manifestText === 'function' ? options.manifestText(manifest) : (options.manifestText ?? JSON.stringify(manifest))],
    ['index.js', 'module.exports = require("lf-fixture-dep");\n'],
    ['lf-external.yaml', options.installEntry ?? INSTALL_ENTRY],
    ['dist/serve.js', START_FILE],
    ['dist/watch.js', WATCH],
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

/** The export's check as a release runs it: the script on the packed file, against the registry, with the source and commit a release gives. */
const exportCheck = (at: World, tarball: string) => exec(process.execPath, [EXPORT_CHECK, tarball, '--registry', at.registry.url, '--source', 'https://github.com/acme/doc', '--revision', 'abc1234'], { cwd: at.scratch, env: at.env });

/** The modules list entry the export's check printed for the ocr role, as JSON. */
function printedEntry(out: string): Record<string, unknown> {
  const line = out.split('\n').find((text) => text.startsWith('The modules list entry for the ocr role'));
  assert.ok(line !== undefined, out);
  const parsed: unknown = JSON.parse(line.slice(line.indexOf('): ') + 3));
  assert.ok(typeof parsed === 'object' && parsed !== null && !Array.isArray(parsed), line);
  return Object.fromEntries(Object.entries(parsed));
}

/** The facts the list entry gives for 1.0.0 in the tests that do not take the export's printed entry: the module and its four pinned packages. */
const FACTS = { engines: '>=24', packages: 5, installedBytes: 4096, installScripts: [], source: 'https://github.com/acme/doc', revision: 'abc1234' };

/** `listen-fire add`, naming the module by its list entry: `entry` when given (with the name and the role put before it), else one with FACTS. */
async function listenFireAdd(at: World, integrity: string, entry?: Record<string, unknown>): Promise<{ code: number; out: string }> {
  const listed = entry ?? { hosts: HOSTS, node: { package: PACKAGE, start: 'lf-external.yaml', versions: { '1.0.0': { integrity, ...FACTS } } } };
  at.list.put(WRITTEN, JSON.stringify({ name: NAME, role: ROLE, ...listed }));
  return exec(lfBinary(), ['add', WRITTEN, '--yes'], { cwd: at.dir, env: at.env });
}

/** The added module named under lf.yaml's `core:`, then `connect`, which starts it and reads its manifest answer; its one setting given unless `settings` is false (an entry listen-fire reads no settings from). */
async function connectAdded(at: World, settings = true): Promise<{ code: number; out: string }> {
  writeFileSync(join(at.dir, 'lf.yaml'), `${readFileSync(join(at.dir, 'lf.yaml'), 'utf8')}\ncore:\n  ${ROLE}: "${NAME}"\n`);
  return exec(lfBinary(), ['connect', WRITTEN, '--yes', ...(settings ? ['--setting', 'watermark=W'] : [])], { cwd: at.dir, env: at.env });
}

const PLACED = (at: World) => join(at.dir, 'lf-modules', `${ROLE}=@acme`, 'doc');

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
  const toolTree = treeOf(join(PLACED(at), 'node_modules'));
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
  assert.equal(existsSync(PLACED(at)), false, 'nothing was placed');
});

// Packed files `listen-fire add` refuses (node_install.rs, at f63fae2122 for these first ones: files_in, pinned_tree, every_dependency_from_the_registry,
// compare_disk), each refused by the export's check too. Not here: a .bin link that lands on node_modules itself, which npm does not make
// (it reads a package's bin paths inside the package), so only the checks' own disk tests reach it.
const REFUSED_BY_BOTH: { what: string; world?: WorldOptions; fixture: FixtureOptions; exportSays: RegExp; toolSays: RegExp; code?: string; todo?: string }[] = [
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
    what: 'an entry of the list marked hasShrinkwrap',
    fixture: { entries: (packages) => void (packages[`node_modules/${EXTRA}`] = { ...packages[`node_modules/${EXTRA}`], hasShrinkwrap: true }) },
    exportSays: /lists lf-fixture-extra@1\.0\.0 at node_modules\/lf-fixture-extra as carrying hasShrinkwrap, so npm would read that package's own list of packages, which this list does not pin/,
    toolSays: /marks the entry node_modules\/lf-fixture-extra as hasShrinkwrap, which makes npm read that package's own shrinkwrap, whose packages this list does not pin/,
    code: 'NODE_MODULE_TREE_DIFFERS',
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
  // Rules listen-fire gained at 008ed11927 (node_install.rs pinned_tree, is_registry_range, every_dependency_pinned, hosts_agree, Tarball::read).
  {
    what: 'an entry of the list that bundles packages',
    fixture: { entries: (packages) => void (packages[`node_modules/${EXTRA}`] = { ...packages[`node_modules/${EXTRA}`], bundleDependencies: true }) },
    exportSays: /lists lf-fixture-extra@1\.0\.0 at node_modules\/lf-fixture-extra as bundling packages inside its own file.*NODE_MODULE_TREE_DIFFERS/,
    toolSays: /as bundling packages inside its own file/,
    code: 'NODE_MODULE_TREE_DIFFERS',
  },
  {
    what: 'an empty range',
    fixture: { extraRange: '' },
    exportSays: /gives "lf-fixture-extra" in its dependencies as "", which is not a version or a range of a package on the registry.*NODE_MODULE_TREE_DIFFERS/,
    toolSays: /gives lf-fixture-extra in its dependencies as , which is not a version or a range of a package on the registry/,
    code: 'NODE_MODULE_TREE_DIFFERS',
  },
  {
    what: 'an optional dependency the list does not pin',
    fixture: { manifest: (manifest) => void (manifest.optionalDependencies = { [OPTIONAL]: '^1.0.0' }) },
    exportSays: /pins no lf-fixture-optional, which @lf-test\/doc-module depends on optionally.*NODE_MODULE_TREE_DIFFERS/,
    toolSays: /pins no lf-fixture-optional, which @lf-test\/doc-module depends on optionally/,
    code: 'NODE_MODULE_TREE_DIFFERS',
  },
  {
    what: 'a dependency the list does not pin, of an entry npm may leave out',
    fixture: { entries: (packages) => void (packages[`node_modules/${EXTRA}`] = { ...packages[`node_modules/${EXTRA}`], optional: true, dependencies: { [OPTIONAL]: '^1.0.0' } }) },
    exportSays: /pins no lf-fixture-optional, which lf-fixture-extra depends on, so npm would choose its version by range.*NODE_MODULE_TREE_DIFFERS/,
    toolSays: /pins no lf-fixture-optional, which lf-fixture-extra depends on, so npm would choose its version by range/,
    code: 'NODE_MODULE_TREE_DIFFERS',
  },
  {
    what: 'no lfNode block',
    fixture: { manifest: (manifest) => void delete manifest.lfNode },
    exportSays: /has no "lfNode" block, which says the hosts the module reaches.*NODE_MODULE_HOSTS_DIFFER/,
    toolSays: /has no .*lfNode.* block, which says the hosts the module reaches/,
    code: 'NODE_MODULE_HOSTS_DIFFER',
  },
  {
    what: 'an lfNode reach that is not a host name',
    fixture: { manifest: (manifest) => void (manifest.lfNode = { reaches: ['Doc.example'] }) },
    exportSays: /"lfNode"\.reaches names "Doc\.example", which is not a host name.*NODE_MODULE_HOSTS_DIFFER/,
    toolSays: /declares in its package\.json that it reaches Doc\.example, and the modules list says it reaches doc\.example/,
    code: 'NODE_MODULE_HOSTS_DIFFER',
  },
  // as_listed and declares_install_script at 008ed11927: a placed package whose own files declare an install script the list does not flag.
  {
    what: 'a placed package whose package.json names a postinstall script the shrinkwrap does not flag',
    world: { depScripts: { postinstall: 'node -e 0' } },
    fixture: {},
    exportSays: /lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep declares an install script \(its package\.json names postinstall\), and .* does not flag it \(hasInstallScript\).*NODE_MODULE_LISTING_DIFFERS/,
    toolSays: /npm placed lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep, whose package\.json declares an install script, and .* does not flag it \(hasInstallScript\)/,
    code: 'NODE_MODULE_TREE_DIFFERS',
  },
  {
    what: 'a placed package with a binding.gyp the shrinkwrap does not flag',
    world: { depFiles: { 'binding.gyp': '{"targets":[]}\n' } },
    fixture: {},
    exportSays: /lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep declares an install script \(it holds a binding\.gyp, which npm builds with node-gyp\).*NODE_MODULE_LISTING_DIFFERS/,
    toolSays: /npm placed lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep, whose package\.json declares an install script, and .* does not flag it \(hasInstallScript\)/,
    code: 'NODE_MODULE_TREE_DIFFERS',
  },
  {
    what: 'a package.json that is not a JSON object',
    fixture: { manifestText: '[]' },
    exportSays: /could not be read: its package\.json is not a JSON object.*NODE_MODULE_PACKAGE_DIFFERS/,
    toolSays: /could not be read: its package\.json is not a JSON object/,
    code: 'NODE_MODULE_PACKAGE_DIFFERS',
  },
  // The root of the module's own shrinkwrap is the module, always, and a leading byte order mark is not read past (serde_json refuses it).
  {
    what: "a shrinkwrap root marked dev: true, for a module whose package.json names a postinstall script",
    fixture: { manifest: (manifest) => void (manifest.scripts = { postinstall: 'node -e 0' }), entries: (packages) => void (packages[''] = { ...packages[''], dev: true }) },
    exportSays: /the root entry \(""\) of the npm-shrinkwrap\.json of @lf-test\/doc-module@1\.0\.0 carries dev: the root is the module itself, which an install always places/,
    toolSays: /marks the entry "" for the package itself as dev, which npm never writes on a root.*\(NODE_MODULE_TREE_DIFFERS\)/,
  },
  {
    what: 'a shrinkwrap whose root entry has no name',
    fixture: { entries: (packages) => void delete packages[''].name },
    exportSays: /the root entry \(""\) of the npm-shrinkwrap\.json of @lf-test\/doc-module@1\.0\.0 names \(no name\)@1\.0\.0: the root is the module itself/,
    toolSays: /gives the entry "" for the package itself no name, which must be "@lf-test\/doc-module"/,
    code: 'NODE_MODULE_TREE_DIFFERS',
  },
  {
    what: 'a shrinkwrap whose root entry has no version',
    fixture: { entries: (packages) => void delete packages[''].version },
    exportSays: /the root entry \(""\) of the npm-shrinkwrap\.json of @lf-test\/doc-module@1\.0\.0 names @lf-test\/doc-module@undefined: the root is the module itself/,
    toolSays: /gives the entry "" for the package itself no version, which must be "1\.0\.0"/,
    code: 'NODE_MODULE_TREE_DIFFERS',
  },
  {
    what: 'a package.json that starts with a byte order mark',
    fixture: { manifestText: (manifest) => `\ufeff${JSON.stringify(manifest)}` },
    exportSays: /could not be read: its package\.json is not a JSON object: it starts with a byte order mark.*NODE_MODULE_PACKAGE_DIFFERS/,
    toolSays: /could not be read: its package\.json is not a JSON object/,
    code: 'NODE_MODULE_PACKAGE_DIFFERS',
  },
];

for (const { what, world: worldOptions, fixture, exportSays, toolSays, code, todo } of REFUSED_BY_BOTH) {
  test(`a packed file with ${what} is refused by the export check and by listen-fire add`, { skip: SKIP, ...(todo === undefined ? {} : { todo }) }, async () => {
    const at = await world(worldOptions);
    const { tarball, integrity } = packFixture(at, fixture);

    const checked = await exportCheck(at, tarball);
    assert.equal(checked.code, 1, checked.out);
    assert.match(checked.out, exportSays);

    const added = await listenFireAdd(at, integrity);
    assert.equal(added.code, 1, added.out);
    assert.match(added.out, toolSays);
    if (code !== undefined) assert.match(added.out, new RegExp(`\\(${code}\\)`));
    assert.equal(existsSync(PLACED(at)), false, 'nothing was placed');
  });
}

test('what the export check passes, listen-fire add installs and the host starts in its role', { skip: SKIP }, async () => {
  const at = await world();
  const { tarball, integrity } = packFixture(at);
  const checked = await exportCheck(at, tarball);
  assert.equal(checked.code, 0, checked.out);
  const added = await listenFireAdd(at, integrity);
  assert.equal(added.code, 0, added.out);
  const connected = await connectAdded(at);
  assert.equal(connected.code, 0, connected.out);
  assert.match(connected.out, /ocr=@acme\/doc answered as a ocr module/);
});

test('a module with a bin: the export check and listen-fire add both install it with the same command links', { skip: SKIP }, async () => {
  const at = await world();
  const { tarball, integrity } = packFixture(at, { manifest: (manifest) => void (manifest.bin = { 'doc-module': 'index.js' }) });
  const checked = await exportCheck(at, tarball);
  assert.equal(checked.code, 0, checked.out);
  const added = await listenFireAdd(at, integrity);
  assert.equal(added.code, 0, added.out);
  const links = (modules: string) => (existsSync(join(modules, '.bin')) ? readdirSync(join(modules, '.bin')).map((name) => `${name} -> ${readlinkSync(join(modules, '.bin', name))}`) : []);
  const toolLinks = links(join(PLACED(at), 'node_modules'));
  assert.deepEqual(toolLinks, [`doc-module -> ../${PACKAGE}/index.js`]);
  assert.deepEqual(links(await exportInstallTree(at, tarball)), toolLinks);
});

// Install entries listen-fire installs and then refuses to start (node_start.rs at 008ed11927: the role, the command's form, the file it
// starts, the entry's env), each refused by the export's check before a release.
const START_REFUSED: { what: string; installEntry: string; exportSays: RegExp; code: string; settings?: false }[] = [
  {
    what: "an adapter's install entry, which fills no role",
    // An adapter's entry declares no settings: listen-fire refuses an adapter's entry that does, before it reads the role.
    installEntry: ['name: doc', 'kind: adapter', `command: [node, node_modules/${PACKAGE}/dist/serve.js]`, ''].join('\n'),
    exportSays: /lf-external\.yaml says it is a "adapter", not a module that fills a role.*NODE_MODULE_ROLE_DIFFERS/,
    code: 'NODE_MODULE_ROLE_DIFFERS',
    settings: false,
  },
  {
    what: 'a command that is not node and a file',
    installEntry: INSTALL_ENTRY.replace('command: [node, ', 'command: [sh, '),
    exportSays: /gives the command \["sh", "node_modules\/@lf-test\/doc-module\/dist\/serve\.js", \.\.\.\], not \[node, <a file in the package>, \.\.\.\].*NODE_MODULE_START_UNREADABLE/,
    code: 'NODE_MODULE_START_UNREADABLE',
  },
  {
    what: 'a command that starts a file of another package',
    installEntry: INSTALL_ENTRY.replace(`node_modules/${PACKAGE}/dist/serve.js`, `node_modules/${DEP}/index.js`),
    exportSays: /starts "node_modules\/lf-fixture-dep\/index\.js", which leads to node_modules\/lf-fixture-dep\/index\.js, outside its package's folder.*NODE_MODULE_START_OUTSIDE/,
    code: 'NODE_MODULE_START_OUTSIDE',
  },
  {
    // Rust's Path::join keeps an absolute path as it is, so listen-fire reads the file from the root of the machine.
    what: 'a command whose file is an absolute path',
    installEntry: INSTALL_ENTRY.replace(`command: [node, node_modules/`, `command: [node, /node_modules/`),
    exportSays: /starts "\/node_modules\/@lf-test\/doc-module\/dist\/serve\.js", which is not there when read as listen-fire reads an absolute path.*NODE_MODULE_START_UNREADABLE/,
    code: 'NODE_MODULE_START_UNREADABLE',
  },
  {
    what: 'an env that sets NODE_OPTIONS',
    installEntry: `${INSTALL_ENTRY}env:\n  NODE_OPTIONS: --require ./x.js\n`,
    exportSays: /sets "NODE_OPTIONS" in `env`.*NODE_MODULE_ENV_REFUSED/,
    code: 'NODE_MODULE_ENV_REFUSED',
  },
];

for (const { what, installEntry, exportSays, code, settings } of START_REFUSED) {
  test(`a packed file with ${what} is refused by the export check, and listen-fire installs it and refuses to start it`, { skip: SKIP }, async () => {
    const at = await world();
    const { tarball, integrity } = packFixture(at, { installEntry });
    const checked = await exportCheck(at, tarball);
    assert.equal(checked.code, 1, checked.out);
    assert.match(checked.out, exportSays);
    const added = await listenFireAdd(at, integrity);
    assert.equal(added.code, 0, added.out);
    const connected = await connectAdded(at, settings);
    assert.notEqual(connected.code, 0, connected.out);
    assert.match(connected.out, new RegExp(`\\(${code}\\)`));
  });
}

// The facts the export prints for the modules list are counted by the one rule: the number of entries under `packages` of the module's own
// shrinkwrap, the root included, leaving out only an entry marked `dev: true`, an optional package counted whether or not npm places it on this
// machine; and the set of those entries that declare install scripts. This fixture has no optional package and no development entry, so that
// rule and the count of what npm placed (the tool at lf-joined8) agree.
test('the entry the export check prints, put in the list as it is, is the one listen-fire add installs', { skip: SKIP }, async () => {
  const at = await world();
  const { tarball, integrity } = packFixture(at);
  const checked = await exportCheck(at, tarball);
  assert.equal(checked.code, 0, checked.out);
  const entry = printedEntry(checked.out);
  const { installedBytes, ...facts } = JSON.parse(JSON.stringify(entry)).node.versions['1.0.0'];
  assert.ok(Number.isInteger(installedBytes) && installedBytes > 0, String(installedBytes));
  assert.deepEqual({ ...entry, node: { ...JSON.parse(JSON.stringify(entry)).node, versions: { '1.0.0': facts } } }, { hosts: HOSTS, node: { package: PACKAGE, start: 'lf-external.yaml', versions: { '1.0.0': { integrity, engines: '>=24', packages: 5, installScripts: [], source: 'https://github.com/acme/doc', revision: 'abc1234' } } } });
  const added = await listenFireAdd(at, integrity, entry);
  assert.equal(added.code, 0, added.out);
});

// An entry that counts the root out (one package less) is the one a tool that leaves a root marked dev out of its count would accept; lf-joined8 still
// refuses it, by the install script its own scan finds in the module, which the shrinkwrap's root does not flag.
test('a shrinkwrap root marked dev: true, listed without the root, is refused by listen-fire add as it is by the export check', { skip: SKIP }, async () => {
  const at = await world();
  const { tarball, integrity } = packFixture(at, { manifest: (manifest) => void (manifest.scripts = { postinstall: 'node -e 0' }), entries: (packages) => void (packages[''] = { ...packages[''], dev: true }) });
  const checked = await exportCheck(at, tarball);
  assert.equal(checked.code, 1, checked.out);
  const added = await listenFireAdd(at, integrity, { hosts: HOSTS, node: { package: PACKAGE, start: 'lf-external.yaml', versions: { '1.0.0': { integrity, ...FACTS, packages: 4 } } } });
  assert.equal(added.code, 1, added.out);
  assert.equal(existsSync(PLACED(at)), false, 'nothing was placed');
});

test('the entry the export check prints, with its package count one less, is refused by listen-fire add by name', { skip: SKIP }, async () => {
  const at = await world();
  const { tarball, integrity } = packFixture(at);
  const checked = await exportCheck(at, tarball);
  assert.equal(checked.code, 0, checked.out);
  const entry = JSON.parse(JSON.stringify(printedEntry(checked.out)));
  entry.node.versions['1.0.0'].packages -= 1;
  const added = await listenFireAdd(at, integrity, entry);
  assert.equal(added.code, 1, added.out);
  assert.match(added.out, /The modules list says ocr=@acme\/doc 1\.0\.0 has 4 packages, and its shrinkwrap pins 5 \(the module included\).*\(NODE_MODULE_LISTING_DIFFERS\)/);
  assert.equal(existsSync(PLACED(at)), false, 'nothing was placed');
});

// A module with an optional package for another system installs with the count the export prints: the tool counts the entries of the module's own
// shrinkwrap (the module, four pinned packages and the one for Windows: 6 entries, of which npm places 5 here), not what npm placed on this machine.
test('the entry the export check prints for a module with an optional package for another system is the one listen-fire add installs', { skip: SKIP }, async () => {
  const at = await world();
  const { tarball, integrity } = packFixture(at, {
    manifest: (manifest) => void (manifest.optionalDependencies = { [OTHER_OS]: '1.0.0' }),
    entries: (packages) => {
      packages[''] = { ...packages[''], optionalDependencies: { [OTHER_OS]: '1.0.0' } };
      packages[`node_modules/${OTHER_OS}`] = { version: '1.0.0', resolved: at.registry.tarballUrl(OTHER_OS, '1.0.0'), integrity: at.pinned[OTHER_OS], optional: true, os: ['win32'] };
    },
  });
  const checked = await exportCheck(at, tarball);
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, /npm left out 1 optional package the list holds, which fails nothing: lf-fixture-win32-only@1\.0\.0/);
  const entry = printedEntry(checked.out);
  assert.equal(JSON.parse(JSON.stringify(entry)).node.versions['1.0.0'].packages, 6, 'the module, its four pinned packages and the one for Windows');
  const added = await listenFireAdd(at, integrity, entry);
  assert.equal(added.code, 0, added.out);
});
