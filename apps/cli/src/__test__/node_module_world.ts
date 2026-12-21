// The npm registry stand in and the project a Node module test installs into, shared by the Node install tests:
// the real binary reads the entry from a list in memory and runs this machine's npm against registry stand ins on
// loopback (https, with a certificate made for the run). npm runs with a scratch HOME, cache, user config and global
// config file, so no setting or token of this machine's user is read or sent.

import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import { createServer as createHttpServer } from 'node:http';
import { createServer, type Server } from 'node:https';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { after } from 'node:test';

import { lf as lfNow } from './example';
import { startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { lfBinary } from './lf_bin';

export const NAME = '@acme/doc';
export const PACKAGE = '@lf-test/doc-module';
export const DEP = 'lf-fixture-dep';
export const PEER = 'lf-fixture-peer';
export const EXTRA = 'lf-fixture-extra';

/** This machine's node and npm, when node is 24 or later and npm sits beside it. */
export function nodeAndNpm(): { node: string; npmCli: string } | undefined {
  const found = spawnSync('node', ['-p', 'process.execPath + "\\n" + process.versions.node'], { encoding: 'utf8' });
  if (found.status !== 0) return undefined;
  const [node, version] = found.stdout.trim().split('\n');
  if (node === undefined || Number(version?.split('.')[0]) < 24) return undefined;
  const npmCli = join(dirname(realpathSync(node)), '..', 'lib', 'node_modules', 'npm', 'bin', 'npm-cli.js');
  return existsSync(npmCli) ? { node, npmCli } : undefined;
}

/** A certificate for 127.0.0.1 made for this run, which the scratch npm config names as its authority. */
export function certificate(): { key: string; cert: string; file: string } | undefined {
  const dir = mkdtempSync(join(tmpdir(), 'lf-node-install-cert-'));
  const made = spawnSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-keyout', join(dir, 'key.pem'), '-out', join(dir, 'cert.pem'), '-days', '2', '-subj', '/CN=127.0.0.1', '-addext', 'subjectAltName=IP:127.0.0.1'], { encoding: 'utf8' });
  if (made.status !== 0) return undefined;
  return { key: readFileSync(join(dir, 'key.pem'), 'utf8'), cert: readFileSync(join(dir, 'cert.pem'), 'utf8'), file: join(dir, 'cert.pem') };
}

export const TOOLS = nodeAndNpm();
export const CERT = TOOLS === undefined ? undefined : certificate();
export const SKIP = TOOLS === undefined ? 'skipped: needs node 24 or later with its npm on the path' : CERT === undefined ? 'skipped: needs openssl to make a certificate for the loopback registry' : false;

export const closing: (() => Promise<void>)[] = [];
after(async () => {
  await Promise.all(closing.map((close) => close()));
});

export const integrityOf = (bytes: Buffer): string => `sha512-${createHash('sha512').update(bytes).digest('base64')}`;

/** A package folder packed as npm packs one: a gzipped tar whose entries sit under `package/`. */
export function pack(scratch: string, files: Record<string, string>): Buffer {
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

export interface Registry {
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
export async function startNpmRegistry(): Promise<Registry> {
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
export async function startOtherHost(): Promise<{ url: string; host: string; seen: () => number }> {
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
export function loggingNpm(at: World, afterCi = ''): { npm: string; commands: () => string[] } {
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
export async function startMirror(of: Registry, other?: { name: string; version: string; tarball: Buffer }): Promise<Registry> {
  const mirror = await startNpmRegistry();
  for (const one of of.published) {
    const changed = other !== undefined && other.name === one.name && other.version === one.version;
    mirror.publish(one.name, one.version, one.manifest, changed ? other.tarball : one.tarball);
  }
  return mirror;
}

export interface World {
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
export interface Top {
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
  /** A shrinkwrap with no entry "" for the package itself. */
  rootless?: boolean;
  /** Fields laid over the shrinkwrap's entry "" for the package itself. */
  root?: Record<string, unknown>;
  /** Fields laid over each optional dependency's shrinkwrap entry as it is written. */
  optionalEntry?: Record<string, unknown>;
  /** The package's `lfNode` block; `null` leaves it out. By default it reaches the list entry's host. */
  lfNode?: unknown;
  /** Fields laid over the package.json inside the file. */
  manifest?: Record<string, unknown>;
}

/** Publishes a version of the top package and returns its integrity. Dependencies are pinned at 1.0.0, a
 *  peer as npm itself records one it installed (`peer: true`), unless `unpinned` leaves them out. */
export function publishTop(at: World, version: string, top: Top = {}): string {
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
    ...(name in (top.optional ?? {}) ? top.optionalEntry : {}),
  });
  const left = top.unpinned === true ? [] : (top.unpinned ?? []);
  const packages: Record<string, unknown> = { '': { name: PACKAGE, version, dependencies, ...optional, ...(top.peers ? { peerDependencies: top.peers } : {}), ...top.root } };
  for (const name of [...Object.keys(dependencies), ...Object.keys(top.optional ?? {})]) if (!left.includes(name)) packages[`node_modules/${name}`] = entry(name, false);
  for (const name of Object.keys(top.peers ?? {})) if (!left.includes(name)) packages[`node_modules/${name}`] = entry(name, true);
  const files: Record<string, string> = {
    'package.json': JSON.stringify(manifest),
    'index.js': `module.exports = require(${JSON.stringify(DEP)});\n`,
    'lf-external.yaml': 'name: doc\nkind: adapter\ncommand: node\nargs: [index.js]\n',
    ...top.files,
  };
  if (top.rootless) delete packages[''];
  if (top.unpinned !== true) files['npm-shrinkwrap.json'] = JSON.stringify({ name: PACKAGE, version, lockfileVersion: 3, requires: true, packages });
  return at.registry.publish(PACKAGE, version, { ...manifest, version }, pack(at.scratch, files));
}

export const LIST_ENTRY = (versions: Record<string, unknown>, hosts: Record<string, unknown> = { hosts: ['doc.example'] }) =>
  JSON.stringify({ name: NAME, ...hosts, node: { package: PACKAGE, start: 'lf-external.yaml', versions } });

/** The facts a list entry records for a version, with npm's integrity of its file. */
export const facts = (integrity: string) => ({
  integrity,
  engines: '>=24',
  packages: 2,
  installedBytes: 4096,
  installScripts: [`${DEP}@1.0.0`],
  source: 'https://github.com/acme/doc',
  revision: 'abc1234',
});

/** The list entry holds exactly these versions, each with its integrity. */
export function listed(at: World, versions: Record<string, string>, hosts?: Record<string, unknown>): void {
  at.list.put(NAME, LIST_ENTRY(Object.fromEntries(Object.entries(versions).map(([version, integrity]) => [version, facts(integrity)])), hosts));
}

/** An npm user config file in the scratch folder: the registry, the run's certificate, and what else is given. */
export function userConfig(scratch: string, registry: string, extra: Record<string, string>): string {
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
export async function world(extraConfig: Record<string, string> = {}): Promise<World> {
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
    // This machine's records of Node installs, kept in the scratch folder: never the user's own.
    LF_INSTALL_RECORDS_DIR: join(scratch, 'install-records'),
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
 *  Run without blocking, since the list and the registry answer from this process. `out` is both streams as they
 *  came; `input`, when given, is piped in. The input is never a terminal. */
export async function run(
  at: World,
  args: string[],
  env: Record<string, string | undefined> = {},
  input?: string,
): Promise<{ code: number; out: string; stdout: string; stderr: string; firstErrAt: number | undefined }> {
  // A variable given as undefined is left out.
  const given = Object.fromEntries(Object.entries({ ...at.env, NODE_NO_WARNINGS: '1', ...env }).filter((entry): entry is [string, string] => entry[1] !== undefined));
  // An input that ends at once when none is given: never a terminal.
  const child = spawn(lfBinary(), args, { cwd: at.dir, stdio: ['pipe', 'pipe', 'pipe'], env: given });
  child.stdin.end(input ?? '');
  let out = '';
  let stdout = '';
  let stderr = '';
  let firstErrAt: number | undefined;
  child.stdout.on('data', (chunk: Buffer) => {
    out += chunk.toString();
    stdout += chunk.toString();
  });
  child.stderr.on('data', (chunk: Buffer) => {
    firstErrAt ??= Date.now();
    out += chunk.toString();
    stderr += chunk.toString();
  });
  const code = await new Promise<number>((done) => child.on('close', (status) => done(status ?? -1)));
  return { code, out, stdout, stderr, firstErrAt };
}

/** Runs `command` on a pseudo terminal and passes on what is written to it as it arrives (python's pty, as
 *  `registry_add.test.ts` does), so the command sees a terminal on its input. */
const ON_A_TERMINAL = `
import os, pty, sys, threading
pid, fd = pty.fork()
if pid == 0:
    if os.environ.get('LF_TEST_OUT_DISCARDED'):
        os.dup2(os.open(os.devnull, os.O_WRONLY), 1)
    if os.environ.get('LF_TEST_ERR_TO'):
        os.dup2(os.open(os.environ['LF_TEST_ERR_TO'], os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), 2)
    os.execvp(sys.argv[1], sys.argv[1:])

def feed():
    while True:
        data = os.read(0, 4096)
        if not data:
            break
        os.write(fd, data)

threading.Thread(target=feed, daemon=True).start()
while True:
    try:
        data = os.read(fd, 4096)
    except OSError:
        break
    if not data:
        break
    os.write(1, data)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
`;

export const NO_PYTHON = spawnSync('python3', ['-c', 'import pty'], { encoding: 'utf8' }).status === 0 ? false : 'skipped: needs python3 with its pty module for a terminal';

/** listen-fire on a terminal: each time `question` is asked, the next of `answers` is typed. Both streams come
 *  through the terminal, in the order written. */
/** `args` run at a pseudo terminal, each match of `question` answered in turn. `outDiscarded` sends the ordinary
 *  output to /dev/null, leaving the error stream at the terminal; `errTo` sends the error stream to that file, as
 *  `2>file` would, leaving the input at the terminal; `env` is added to the world's. */
export interface AtATerminal {
  outDiscarded?: boolean;
  errTo?: string;
  env?: Record<string, string>;
}

export async function onATerminal(at: World, args: string[], question: RegExp, answers: string[], how: AtATerminal = {}): Promise<{ code: number; out: string; asked: number }> {
  const env = { ...at.env, NODE_NO_WARNINGS: '1', ...how.env, ...(how.outDiscarded ? { LF_TEST_OUT_DISCARDED: '1' } : {}), ...(how.errTo === undefined ? {} : { LF_TEST_ERR_TO: how.errTo }) };
  const child = spawn('python3', ['-c', ON_A_TERMINAL, lfBinary(), ...args], { cwd: at.dir, env });
  let out = '';
  let asked = 0;
  const answer = () => {
    const seen = out.split(question).length - 1;
    while (asked < seen) {
      child.stdin.write(`${answers[asked] ?? ''}\n`);
      asked += 1;
    }
  };
  child.stdout.on('data', (chunk: Buffer) => {
    out += chunk.toString();
    answer();
  });
  child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
  // A question never seen is never answered: closing the terminal then ends listen-fire too.
  const stop = setTimeout(() => child.kill(), 90_000);
  const code = await new Promise<number>((done) => child.on('close', (status) => done(status ?? -1)));
  clearTimeout(stop);
  return { code, out: out.replace(/\r\n/g, '\n'), asked };
}

export function lockOf(dir: string): { modules: Record<string, Record<string, unknown>> } {
  return JSON.parse(readFileSync(join(dir, 'lf.lock'), 'utf8'));
}

export const lockText = (at: World): string | undefined => (existsSync(join(at.dir, 'lf.lock')) ? readFileSync(join(at.dir, 'lf.lock'), 'utf8') : undefined);

/** Nothing of the module is left: no folder for it, no partial folder, and `lf.lock` as it was. */
export function nothingLeft(at: World, lockBefore: string | undefined): void {
  const modules = join(at.dir, 'lf-modules');
  const left = existsSync(modules) ? readdirSync(modules) : [];
  assert.deepEqual(left, [], `lf-modules/ holds ${left.join(', ')}`);
  assert.equal(lockText(at), lockBefore);
}

export const escaped = (text: string): string => text.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&');

export const installed = (at: World, name: string): string => join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules', name);

/** The lock entry `add` writes for `version`. */
export const lockEntry = (version: string, integrity: string) => ({ listed: true, node: { engines: '>=24', integrity, package: PACKAGE, start: 'lf-external.yaml' }, range: '1', version });

/** A clone of a project that added the module: `lf.lock` pins it, and nothing is installed. */
export function cloned(at: World, version: string, integrity: string): string {
  const text = `${JSON.stringify({ lockVersion: 2, modules: { [NAME]: lockEntry(version, integrity) } }, null, 2)}\n`;
  writeFileSync(join(at.dir, 'lf.lock'), text);
  return text;
}
