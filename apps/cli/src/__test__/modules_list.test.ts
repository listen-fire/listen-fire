// `listen-fire add @scope/name` end to end: the real binary reads the module's
// entry from a modules list in memory (fake_modules_list.ts), then fetches the
// module from the registry the entry names (fake_registry.ts). Each test has a
// fresh project, list, registry and download cache. Nothing reaches the network.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfNow } from './example';
import { entryFor, startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { startFakeRegistry, type FakeRegistry, type PushedEntry } from './fake_registry';
import { lf } from './interactive';
import { lfBinary } from './lf_bin';
import { ON_A_TERMINAL, SKIP_WITHOUT_PYTHON } from './on_a_terminal';

const NAME = '@acme/weather';
const REPOSITORY = 'listen-fire/modules/weather';
const HOST = 'api.weather.example';
const WASM = Buffer.from('\0asm weather component bytes');
const REPLACED = Buffer.from('\0asm weather component bytes, replaced after review');
const OTHER = '@acme/other';
const OTHER_REPOSITORY = 'acme/other';

function weather(version: string, fields: Record<string, unknown> = {}): PushedEntry {
  return { manifest: { name: NAME, version, protocol: 2, protocolMinor: 0, runs: 'component', reaches: [HOST], ...fields }, wasm: WASM };
}

const closing: (() => Promise<void>)[] = [];
after(async () => {
  await Promise.all(closing.map((close) => close()));
});

interface World {
  dir: string;
  env: Record<string, string>;
  list: FakeModulesList;
  registry: FakeRegistry;
}

/** A fresh project, with a list and a registry that hold nothing yet. */
async function world(): Promise<World> {
  const list = await startFakeModulesList();
  const registry = await startFakeRegistry();
  closing.push(() => list.close(), () => registry.close());
  const parent = mkdtempSync(join(tmpdir(), 'lf-modules-list-'));
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  return { dir: join(parent, 'proj'), env: { LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(parent, 'cache') }, list, registry };
}

/** Pushes weather `version` to the registry and lists it with the checksum of the release, which it returns. */
function release(at: World, version: string, fields: Record<string, unknown> = {}): string {
  const digest = at.registry.push(REPOSITORY, version, weather(version, fields));
  at.list.listVersion(NAME, version, digest);
  return digest;
}

const checksumOf = (file: Buffer): string => `sha256:${createHash('sha256').update(file).digest('hex')}`;

/** What MODULE_CHECKSUM_NOT_LISTED says up to what did not happen. */
function differs(version: string, found: string, listed: string): string {
  return `The checksum of the release ${NAME} ${version} in the registry is not the one the modules list records. It covers the module's file and its manifest. The registry's is ${found}. The list records ${listed}.`;
}

/** `world()`, with weather 1.0.0 in the registry and listed with the one host it reaches. */
async function listed(hosts: string[] = [HOST]): Promise<World> {
  const at = await world();
  at.list.put(NAME, entryFor(at.registry, NAME, hosts));
  release(at, '1.0.0');
  return at;
}

/** @acme/other `version` in the registry, which is in no list: it is added by its address. */
function pushOther(at: World, version: string): void {
  at.registry.push(OTHER_REPOSITORY, version, { manifest: { name: OTHER, version, protocol: 2, protocolMinor: 0, runs: 'component', reaches: [HOST] }, wasm: WASM });
}

/** Every file under `lf-modules/` with its bytes, and `lf.lock`'s text: what a refused command must leave as it was. */
function projectFiles(dir: string): Record<string, string> {
  const modules = join(dir, 'lf-modules');
  const files = readdirSync(modules, { recursive: true, encoding: 'utf8' }).filter((path) => statSync(join(modules, path)).isFile());
  return Object.fromEntries([['lf.lock', readFileSync(join(dir, 'lf.lock'), 'utf8')], ...files.map((path) => [path, readFileSync(join(modules, path)).toString('base64')])]);
}

async function run(at: { dir: string; env: Record<string, string> }, ...args: string[]): Promise<{ code: number; out: string }> {
  return lf(at.dir, args, { env: at.env }).done;
}

function nothingAdded(dir: string): void {
  assert.equal(existsSync(join(dir, 'lf-modules')), false, 'no lf-modules/');
  assert.equal(existsSync(join(dir, 'lf.lock')), false, 'no lf.lock');
}

function lockOf(dir: string): { modules: Record<string, Record<string, unknown>> } {
  return JSON.parse(readFileSync(join(dir, 'lf.lock'), 'utf8'));
}

test('add by name reads one entry and adds from its address', async () => {
  const at = await listed();
  const added = await run(at, 'add', NAME, '--yes');
  assert.equal(added.code, 0, added.out);
  const address = `${at.registry.address}/${REPOSITORY}`;
  assert.deepEqual(at.list.requests, ['/list/@acme/weather.json']);
  assert.equal(lockOf(at.dir).modules[NAME]?.source, address);
  assert.deepEqual(readFileSync(join(at.dir, 'lf-modules', NAME, 'module.wasm')), WASM);
  assert.ok(added.out.split('\n').some((line) => line.includes('in the modules list') && line.includes(address)), added.out);
  assert.ok(!added.out.includes('not from the modules list'), added.out);
});

test('a name that is not listed says both ways on', async () => {
  const at = await world();
  at.registry.push(REPOSITORY, '1.0.0', weather('1.0.0'));
  const refused = await run(at, 'add', NAME, '--yes');
  assert.equal(refused.code, 1, refused.out);
  assert.ok(
    refused.out.includes(
      `${NAME} is not in the modules list (${at.list.base}/${NAME}.json). If you know where it is published, add it by its address: listen-fire add <registry>/<path>. To get a module listed, see https://github.com/listen-fire/modules. (MODULE_NOT_LISTED)`,
    ),
    refused.out,
  );
  assert.deepEqual(at.registry.requests, [], 'the registry was asked nothing');
  nothingAdded(at.dir);
});

test('a version that reaches an unlisted host is refused, with and without --yes', async () => {
  const at = await world();
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST]));
  release(at, '1.0.0', { reaches: [HOST, 'stats.acme.example'] });
  const message = `${NAME} 1.0.0 may send requests to hosts its entry in the modules list does not allow: stats.acme.example. The entry allows: ${HOST}. Nothing was added. Add a version that fits, or ask the module's author to get the entry changed. (MODULE_HOST_NOT_LISTED)`;
  for (const args of [['add', NAME, '--yes'], ['add', NAME]]) {
    const refused = await run(at, ...args);
    assert.equal(refused.code, 1, refused.out);
    assert.ok(refused.out.includes(message), refused.out);
    assert.ok(!refused.out.includes('It runs inside listen-fire'), 'nothing is shown for a yes');
    nothingAdded(at.dir);
  }
  assert.ok(!at.registry.requests.some((r) => r.path.includes('/blobs/')), 'no file was fetched');
});

const ANY_HOST = 'Its forecasts link to maps on hosts its documentation does not name.';

test('add shows any host and the reason before anything is fetched', { skip: SKIP_WITHOUT_PYTHON }, async () => {
  const at = await world();
  at.list.put(NAME, { ...entryFor(at.registry, NAME, [HOST]), reachesAnyHost: ANY_HOST });
  release(at, '1.0.0', { reachesAnyHost: ANY_HOST });
  const child = spawn('python3', ['-c', ON_A_TERMINAL, lfBinary(), 'add', NAME, '--dir', at.dir], { env: { ...process.env, ...at.env } });
  let out = '';
  child.stdout.on('data', (c) => (out += c));
  child.stderr.on('data', (c) => (out += c));
  child.stdin.end('n\n');
  const code = await new Promise<number>((resolve) => child.on('close', (c) => resolve(c ?? -1)));
  assert.equal(code, 1, out);
  const lines = out.split(/\r?\n/);
  const said = lines.indexOf(`It may send requests to any host. The module says why: "${ANY_HOST}"`);
  assert.ok(said > 0, out);
  assert.equal(lines[said + 1], `It names: ${HOST}`, out);
  assert.ok(!out.includes('It may send requests to: '), out);
  assert.match(out, /Add it\? \[y\/N\]/);
  assert.match(out, /Nothing was added\./);
  assert.ok(!at.registry.requests.some((r) => r.path.includes('/blobs/')), 'no file was fetched');
  nothingAdded(at.dir);
});

test('add asks on an any host reason of the most the list takes, whole, with no ellipsis', { skip: SKIP_WITHOUT_PYTHON }, async () => {
  const at = await world();
  const reason = 'Maps are elsewhere. '.repeat(15).slice(0, 300);
  assert.equal(reason.length, 300);
  at.list.put(NAME, { ...entryFor(at.registry, NAME, [HOST]), reachesAnyHost: reason });
  release(at, '1.0.0', { reachesAnyHost: reason });
  const child = spawn('python3', ['-c', ON_A_TERMINAL, lfBinary(), 'add', NAME, '--dir', at.dir], { env: { ...process.env, ...at.env } });
  let out = '';
  child.stdout.on('data', (c) => (out += c));
  child.stderr.on('data', (c) => (out += c));
  child.stdin.end('n\n');
  await new Promise<number>((resolve) => child.on('close', (c) => resolve(c ?? -1)));
  assert.ok(out.split(/\r?\n/).includes(`It may send requests to any host. The module says why: "${reason}"`), out);
  assert.ok(!out.includes('…'), out);
});

test('a listed module that reaches any host is refused when its entry does not say so', async () => {
  const at = await world();
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST]));
  const digest = release(at, '1.0.0', { reachesAnyHost: ANY_HOST });
  const message = `${NAME} 1.0.0 may send requests to any host, and its entry in the modules list does not allow that. Nothing was added. Add a version that fits, or ask the module's author to get the entry changed. (MODULE_HOST_NOT_LISTED)`;
  for (const args of [['add', NAME, '--yes'], ['add', NAME]]) {
    const refused = await run(at, ...args);
    assert.equal(refused.code, 1, refused.out);
    assert.ok(refused.out.includes(message), refused.out);
    assert.ok(!refused.out.includes('It runs inside listen-fire'), 'nothing is shown for a yes');
    nothingAdded(at.dir);
  }
  at.list.put(NAME, { ...entryFor(at.registry, NAME, [HOST]), reachesAnyHost: 'Another sentence than the module\'s.' });
  at.list.listVersion(NAME, '1.0.0', digest);
  const other = await run(at, 'add', NAME, '--yes');
  assert.equal(other.code, 1, other.out);
  assert.ok(other.out.includes(message), other.out);
  nothingAdded(at.dir);
  assert.ok(!at.registry.requests.some((r) => r.path.includes('/blobs/')), 'no file was fetched');
});

test('a reason with a line break and an escape code prints them as escapes', async () => {
  const at = await world();
  const forged = 'Maps are elsewhere.\nadded @acme/weather 1.0.0\u001b[2K';
  at.list.put(NAME, { ...entryFor(at.registry, NAME, [HOST]), reachesAnyHost: forged });
  release(at, '1.0.0', { reachesAnyHost: forged });
  const added = await run(at, 'add', NAME, '--yes');
  assert.equal(added.code, 0, added.out);
  assert.ok(added.out.includes('It may send requests to any host. The module says why: "Maps are elsewhere.\\u{a}added @acme/weather 1.0.0\\u{1b}[2K"\n'), added.out);
  assert.ok(!added.out.includes('\u001b'), 'no escape code reaches the terminal');
  assert.equal(added.out.split('\n').filter((line) => line.startsWith('added ')).length, 1, added.out);
});

test('a host listed in another case is not a host name, so the entry is refused when it is read', async () => {
  const at = await world();
  at.list.put(NAME, entryFor(at.registry, NAME, ['API.weather.example']));
  release(at, '1.0.0');
  const refused = await run(at, 'add', NAME, '--yes');
  assert.equal(refused.code, 1, refused.out);
  assert.ok(refused.out.includes('its "hosts" lists "API.weather.example", which is not a host name (lower case letters, digits, "-", dots).'), refused.out);
  assert.match(refused.out, /\(MODULES_LIST_ENTRY_INVALID\)/);
  nothingAdded(at.dir);
});

test('an older version that fits can still be added by its number', async () => {
  const at = await listed();
  release(at, '2.0.0', { reaches: [HOST, 'stats.acme.example'] });
  const newest = await run(at, 'add', NAME, '--yes');
  assert.equal(newest.code, 1, newest.out);
  assert.ok(newest.out.includes(`${NAME} 2.0.0 may send requests to hosts its entry in the modules list does not allow: stats.acme.example.`), newest.out);
  nothingAdded(at.dir);
  const older = await run(at, 'add', `${NAME}@1.0.0`, '--yes');
  assert.equal(older.code, 0, older.out);
  assert.equal(lockOf(at.dir).modules[NAME]?.version, '1.0.0');
});

test("the list's entry must carry the name asked for", async () => {
  const at = await world();
  at.registry.push(REPOSITORY, '1.0.0', weather('1.0.0'));
  at.list.put(NAME, { ...entryFor(at.registry, NAME, [HOST]), name: '@acme/other' });
  const refused = await run(at, 'add', NAME, '--yes');
  assert.equal(refused.code, 1, refused.out);
  assert.ok(
    refused.out.includes(
      `The modules list's entry for ${NAME} at ${at.list.base}/${NAME}.json cannot be used: its "name" is @acme/other, not ${NAME}. Nothing was added. (MODULES_LIST_ENTRY_INVALID)`,
    ),
    refused.out,
  );
  assert.deepEqual(at.registry.requests, []);
  nothingAdded(at.dir);
});

test('an entry whose address is not an address is refused', async () => {
  const at = await world();
  at.registry.push(REPOSITORY, '1.0.0', weather('1.0.0'));
  for (const address of [`user@${at.registry.address}/${REPOSITORY}`, `${at.registry.address}/Listen-Fire/modules/weather`, `${at.registry.address}/${REPOSITORY}/`]) {
    at.list.put(NAME, { name: NAME, address, hosts: [HOST] });
    const refused = await run(at, 'add', NAME, '--yes');
    assert.equal(refused.code, 1, refused.out);
    assert.ok(refused.out.includes(`cannot be used: its "address" is "${address}", which is not a registry address. Nothing was added. (MODULES_LIST_ENTRY_INVALID)`), refused.out);
  }
  assert.deepEqual(at.registry.requests, []);
  nothingAdded(at.dir);
});

test('a redirect from the list is not followed', async () => {
  const at = await listed();
  const elsewhere: string[] = [];
  const other = createServer((request, response) => {
    elsewhere.push(request.url ?? '');
    response.end(JSON.stringify(entryFor(at.registry, NAME, [HOST])));
  });
  await new Promise<void>((done) => other.listen(0, '127.0.0.1', done));
  closing.push(() => new Promise<void>((done) => other.close(() => done())));
  const bound: AddressInfo | string | null = other.address();
  if (bound === null || typeof bound === 'string') throw new Error('the other server has no port');
  const port = bound.port;
  const location = `http://127.0.0.1:${port}/list/${NAME}.json`;
  at.list.answerWith(NAME, { status: 302, headers: { location } });
  const refused = await run(at, 'add', NAME, '--yes');
  assert.equal(refused.code, 1, refused.out);
  assert.ok(
    refused.out.includes(
      `The modules list could not be read at ${at.list.base}/${NAME}.json: it sent the request elsewhere (${location}), and listen-fire does not follow that. Nothing was added. To add a module without the list, give its address: listen-fire add <registry>/<path>. (MODULES_LIST_UNREACHABLE)`,
    ),
    refused.out,
  );
  assert.deepEqual(elsewhere, [], 'the other server was asked nothing');
  assert.deepEqual(at.list.requests, ['/list/@acme/weather.json'], 'one request');
  assert.deepEqual(at.registry.requests, []);
  nothingAdded(at.dir);
});

test('an answer longer than 64 KiB, or JSON that is not an object, is refused', async () => {
  const at = await world();
  at.registry.push(REPOSITORY, '1.0.0', weather('1.0.0'));
  const long = JSON.stringify({ ...entryFor(at.registry, NAME, [HOST]), source: 'x'.repeat(65 * 1024) });
  const cases: [string, string][] = [
    [long, 'it is longer than 64 KiB'],
    ['[]', 'it is not a JSON object'],
    ['7', 'it is not a JSON object'],
    ['null', 'it is not a JSON object'],
    ['{"name": "@acme/weather\\u001b[2Kadded", "address": "x", "hosts": []}', 'its "name" is @acme/weather\\u{1b}[2Kadded, not @acme/weather'],
  ];
  for (const [body, why] of cases) {
    at.list.put(NAME, body);
    const refused = await run(at, 'add', NAME, '--yes');
    assert.equal(refused.code, 1, refused.out);
    assert.ok(refused.out.includes(`cannot be used: ${why}. Nothing was added. (MODULES_LIST_ENTRY_INVALID)`), refused.out);
    assert.ok(!refused.out.includes('\u001b'), 'no control character reaches the terminal');
  }
  assert.deepEqual(at.registry.requests, []);
  nothingAdded(at.dir);
});

test('an address needs no list', async () => {
  const at = await listed();
  const added = await run({ ...at, env: { ...at.env, LF_MODULES_LIST: 'http://x.example/nonsense' } }, 'add', `${at.registry.address}/${REPOSITORY}`, '--yes');
  assert.equal(added.code, 0, added.out);
  assert.ok(added.out.includes('not from the modules list'), added.out);
  assert.deepEqual(at.list.requests, []);
  assert.equal(lockOf(at.dir).modules[NAME]?.source, `${at.registry.address}/${REPOSITORY}`);
});

test('a module that calls itself @lf/ can be added by its address', async () => {
  const at = await world();
  at.registry.push('acme/airtable', '0.14.1', { manifest: { name: '@lf/airtable', version: '0.14.1', protocol: 2, runs: 'component', reaches: ['api.airtable.com'] }, wasm: WASM });
  const added = await run(at, 'add', `${at.registry.address}/acme/airtable`, '--yes');
  assert.equal(added.code, 0, added.out);
  assert.equal(lockOf(at.dir).modules['@lf/airtable']?.source, `${at.registry.address}/acme/airtable`);
  assert.ok(added.out.includes('not from the modules list'), added.out);
  assert.deepEqual(at.list.requests, []);
});

// `run` is not part of this proof: the module here is a few bytes, not a component that can start.
// registry_airtable.test.ts runs a real one with its modules list closed. `update` of a module added
// by name reads the list, so it has its own test below.
test('install and check work with the list down', async () => {
  const at = await listed();
  const added = await run(at, 'add', NAME, '--yes');
  assert.equal(added.code, 0, added.out);
  await at.list.close();
  const asked = at.list.requests.length;
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-modules-list-checkout-')), 'proj');
  mkdirSync(dir, { recursive: true });
  for (const name of ['lf.yaml', 'lf.lock', 'movements']) cpSync(join(at.dir, name), join(dir, name), { recursive: true });
  const clean = { dir, env: { ...at.env, LF_MODULES_LIST: 'http://x.example/nonsense' } };
  const installed = await run(clean, 'install', '--frozen');
  assert.equal(installed.code, 0, installed.out);
  assert.deepEqual(readFileSync(join(dir, 'lf-modules', NAME, 'module.wasm')), WASM);
  const checked = await run(clean, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.equal(at.list.requests.length, asked, 'the list was asked nothing more');
});

test('add offers only listed versions', async () => {
  const at = await world();
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST]));
  release(at, '1.0.0');
  release(at, '1.1.0');
  at.registry.push(REPOSITORY, '1.2.0', weather('1.2.0'));
  const added = await run(at, 'add', NAME, '--yes');
  assert.equal(added.code, 0, added.out);
  assert.equal(lockOf(at.dir).modules[NAME]?.version, '1.1.0');
  assert.ok(!at.registry.requests.some((r) => r.path.includes('/tags/list')), 'the registry was not asked for its versions');
});

test('a version the list does not hold cannot be added by its number', async () => {
  const at = await world();
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST]));
  release(at, '1.0.0');
  release(at, '1.1.0');
  at.registry.push(REPOSITORY, '1.2.0', weather('1.2.0'));
  for (const asked of ['1.2.0', '1.2', '2']) {
    const refused = await run(at, 'add', `${NAME}@${asked}`, '--yes');
    assert.equal(refused.code, 1, refused.out);
    assert.ok(
      refused.out.includes(
        `${NAME} has no version matching ${asked} in the modules list. The list holds 1.0.0 and 1.1.0. A version is listed once its author's pull request to the list is merged. Nothing was added. (MODULE_VERSION_NOT_LISTED)`,
      ),
      refused.out,
    );
    nothingAdded(at.dir);
  }
  assert.deepEqual(at.registry.requests, [], 'the registry was asked nothing');
});

test('a file replaced after it was listed is refused', async () => {
  const at = await world();
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST]));
  const reviewed = release(at, '1.0.0');
  pushOther(at, '1.0.0');
  assert.equal((await run(at, 'add', `${at.registry.address}/${OTHER_REPOSITORY}`, '--yes')).code, 0);
  const before = projectFiles(at.dir);
  const replaced = at.registry.push(REPOSITORY, '1.0.0', { ...weather('1.0.0'), wasm: REPLACED });
  const message = `${differs('1.0.0', replaced, reviewed)} Nothing was added. Add another version the list holds, or tell the module's author. (MODULE_CHECKSUM_NOT_LISTED)`;
  for (const args of [['add', NAME, '--yes'], ['add', NAME]]) {
    const refused = await run(at, ...args);
    assert.equal(refused.code, 1, refused.out);
    assert.ok(refused.out.includes(message), refused.out);
    assert.ok(!refused.out.includes('It runs inside listen-fire'), 'nothing is shown for a yes');
    assert.deepEqual(projectFiles(at.dir), before, 'lf.lock and lf-modules/ are as they were');
  }
  assert.ok(!at.registry.requests.some((r) => r.path.includes(checksumOf(REPLACED))), 'the replaced file was not fetched');
});

test('update takes the newest listed version and refuses a replaced file', async () => {
  const at = await listed();
  assert.equal((await run(at, 'add', NAME, '--yes')).code, 0);
  release(at, '1.1.0');
  at.registry.push(REPOSITORY, '1.2.0', weather('1.2.0'));
  const updated = await run(at, 'update');
  assert.equal(updated.code, 0, updated.out);
  assert.match(updated.out, /^@acme\/weather: 1\.0\.0 to 1\.1\.0$/m);
  assert.equal(lockOf(at.dir).modules[NAME]?.listed, true);
  assert.ok(!at.registry.requests.some((r) => r.path.includes('/tags/list')), 'the registry was not asked for its versions');
  const reviewed = release(at, '1.3.0');
  const replaced = at.registry.push(REPOSITORY, '1.3.0', { ...weather('1.3.0'), wasm: REPLACED });
  const before = projectFiles(at.dir);
  const refused = await run(at, 'update');
  assert.equal(refused.code, 1, refused.out);
  assert.ok(
    refused.out.includes(`${differs('1.3.0', replaced, reviewed)} ${NAME} was not updated. The project keeps running 1.1.0. Tell the module's author. (MODULE_CHECKSUM_NOT_LISTED)`),
    refused.out,
  );
  assert.deepEqual(projectFiles(at.dir), before, 'lf.lock and lf-modules/ are as they were');
});

const STATS = 'stats.acme.example';

test('a version pushed again with the same file and other hosts is refused', async () => {
  const at = await world();
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST, STATS]));
  const reviewed = release(at, '1.0.0');
  // The entry allows the extra host, so only the checksum of the release can tell the two apart.
  const pushedAgain = at.registry.push(REPOSITORY, '1.0.0', weather('1.0.0', { reaches: [HOST, STATS] }));
  for (const args of [['add', NAME, '--yes'], ['add', NAME]]) {
    const refused = await run(at, ...args);
    assert.equal(refused.code, 1, refused.out);
    assert.ok(refused.out.includes(`${differs('1.0.0', pushedAgain, reviewed)} Nothing was added.`), refused.out);
    assert.match(refused.out, /\(MODULE_CHECKSUM_NOT_LISTED\)/);
    nothingAdded(at.dir);
  }
  assert.ok(!at.registry.requests.some((r) => r.path.includes('/blobs/')), 'no file was fetched');
});

test('an update to a version pushed again with the same file and other hosts is refused', async () => {
  const at = await world();
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST, STATS]));
  // The version held already reaches the extra host, so UPDATE_NEW_HOSTS has nothing to say.
  release(at, '1.0.0', { reaches: [HOST, STATS] });
  assert.equal((await run(at, 'add', NAME, '--yes')).code, 0);
  const reviewed = release(at, '1.1.0');
  const pushedAgain = at.registry.push(REPOSITORY, '1.1.0', weather('1.1.0', { reaches: [HOST, STATS] }));
  const before = projectFiles(at.dir);
  const refused = await run(at, 'update');
  assert.equal(refused.code, 1, refused.out);
  assert.ok(refused.out.includes(`${differs('1.1.0', pushedAgain, reviewed)} ${NAME} was not updated. The project keeps running 1.0.0.`), refused.out);
  assert.match(refused.out, /\(MODULE_CHECKSUM_NOT_LISTED\)/);
  assert.deepEqual(projectFiles(at.dir), before, 'lf.lock and lf-modules/ are as they were');
});

test('update refuses a listed release that reaches a host the entry does not allow', async () => {
  const at = await listed();
  assert.equal((await run(at, 'add', NAME, '--yes')).code, 0);
  release(at, '1.1.0', { reaches: [HOST, STATS] });
  const before = projectFiles(at.dir);
  const refused = await run(at, 'update');
  assert.equal(refused.code, 1, refused.out);
  assert.ok(
    refused.out.includes(
      `${NAME} 1.1.0 may send requests to hosts its entry in the modules list does not allow: ${STATS}. The entry allows: ${HOST}. ${NAME} was not updated. The project keeps running 1.0.0. Ask the module's author to get the entry changed. (MODULE_HOST_NOT_LISTED)`,
    ),
    refused.out,
  );
  assert.deepEqual(projectFiles(at.dir), before, 'lf.lock and lf-modules/ are as they were');
});

test('a replaced release that also reaches a new host is reported as replaced', async () => {
  const at = await world();
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST]));
  const held = release(at, '1.0.0');
  assert.equal((await run(at, 'add', NAME, '--yes')).code, 0);
  const reviewed = release(at, '1.1.0');
  const replaced = at.registry.push(REPOSITORY, '1.1.0', { ...weather('1.1.0', { reaches: [HOST, STATS] }), wasm: REPLACED });
  const before = projectFiles(at.dir);
  const adding = await run(at, 'add', `${NAME}@1.1.0`, '--yes');
  assert.equal(adding.code, 1, adding.out);
  assert.ok(
    adding.out.includes(`${differs('1.1.0', replaced, reviewed)} Nothing was added. Add another version the list holds, or tell the module's author. (MODULE_CHECKSUM_NOT_LISTED)`),
    adding.out,
  );
  assert.deepEqual(projectFiles(at.dir), before, 'lf.lock and lf-modules/ are as they were');
  const updated = `${differs('1.1.0', replaced, reviewed)} ${NAME} was not updated. The project keeps running 1.0.0. Tell the module's author. (MODULE_CHECKSUM_NOT_LISTED)`;
  // The entry does not allow the new host: its hosts would refuse the release first.
  const byEntry = await run(at, 'update', NAME);
  // The entry allows the new host, but the version held does not reach it: the version held would refuse it first.
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST, STATS]));
  at.list.listVersion(NAME, '1.0.0', held);
  at.list.listVersion(NAME, '1.1.0', reviewed);
  const byHeld = await run(at, 'update', NAME);
  for (const refused of [byEntry, byHeld]) {
    assert.equal(refused.code, 1, refused.out);
    assert.ok(refused.out.includes(updated), refused.out);
  }
  assert.deepEqual(projectFiles(at.dir), before, 'lf.lock and lf-modules/ are as they were');
});

test('update of a listed module with the list down changes nothing and says why', async () => {
  const at = await listed();
  assert.equal((await run(at, 'add', NAME, '--yes')).code, 0);
  pushOther(at, '1.0.0');
  assert.equal((await run(at, 'add', `${at.registry.address}/${OTHER_REPOSITORY}`, '--yes')).code, 0);
  release(at, '1.0.1');
  pushOther(at, '1.0.1');
  await at.list.close();
  const updated = await run(at, 'update');
  assert.equal(updated.code, 1, updated.out);
  assert.ok(
    updated.out.includes(`The modules list could not be read at ${at.list.base}/${NAME}.json: `) &&
      updated.out.includes(`. ${NAME} was not updated. The project keeps running 1.0.0. Try again later. (MODULES_LIST_UNREACHABLE)`),
    updated.out,
  );
  assert.match(updated.out, /^@acme\/other: 1\.0\.0 to 1\.0\.1$/m);
  assert.equal(lockOf(at.dir).modules[NAME]?.version, '1.0.0');
  assert.equal(lockOf(at.dir).modules[OTHER]?.version, '1.0.1');
});

test('update of a module whose entry is gone, or names another address, is refused, and check still passes', async () => {
  const at = await listed();
  assert.equal((await run(at, 'add', NAME, '--yes')).code, 0);
  const newer = release(at, '1.0.1');
  const before = projectFiles(at.dir);
  at.list.remove(NAME);
  const gone = await run(at, 'update');
  assert.equal(gone.code, 1, gone.out);
  assert.ok(
    gone.out.includes(
      `${NAME} is no longer in the modules list (${at.list.base}/${NAME}.json). It was not updated. The project keeps running 1.0.0. To keep that version, do nothing. To stop using it, run listen-fire remove ${NAME}. (MODULE_NOT_LISTED)`,
    ),
    gone.out,
  );
  assert.deepEqual(projectFiles(at.dir), before);
  assert.equal((await run(at, 'check')).code, 0);
  const moved = `${at.registry.address}/acme/weather`;
  at.list.put(NAME, { ...entryFor(at.registry, NAME, [HOST]), address: moved });
  at.list.listVersion(NAME, '1.0.1', newer);
  const elsewhere = await run(at, 'update', NAME);
  assert.equal(elsewhere.code, 1, elsewhere.out);
  assert.ok(
    elsewhere.out.includes(
      `The modules list now names ${moved} for ${NAME}, but lf.lock pins it from ${at.registry.address}/${REPOSITORY}. It was not updated. To move to the new address, run listen-fire remove ${NAME}, then listen-fire add ${NAME}. (MODULE_SOURCE_DIFFERS)`,
    ),
    elsewhere.out,
  );
  assert.deepEqual(projectFiles(at.dir), before);
  const checked = await run(at, 'check');
  assert.equal(checked.code, 0, checked.out);
});

test('a module added by name is not replaced by adding its address', async () => {
  const at = await listed();
  assert.equal((await run(at, 'add', NAME, '--yes')).code, 0);
  at.registry.push(REPOSITORY, '1.1.0', weather('1.1.0'));
  const before = projectFiles(at.dir);
  const asked = at.registry.requests.length;
  for (const args of [['add', `${at.registry.address}/${REPOSITORY}`, '--yes'], ['add', `${at.registry.address}/${REPOSITORY}`]]) {
    const refused = await run(at, ...args);
    assert.equal(refused.code, 1, refused.out);
    assert.ok(
      refused.out.includes(
        `${NAME} was added from the modules list, which checks every version of it. Nothing was added. To take it from its address instead, remove it first: listen-fire remove ${NAME} (MODULE_ADDED_BY_NAME)`,
      ),
      refused.out,
    );
    assert.deepEqual(projectFiles(at.dir), before, 'lf.lock and lf-modules/ are as they were');
  }
  assert.equal(at.registry.requests.length, asked, 'the registry was asked nothing');
});

test('a module added by its address becomes listed when added by name', async () => {
  const at = await listed();
  assert.equal((await run(at, 'add', `${at.registry.address}/${REPOSITORY}`, '--yes')).code, 0);
  assert.ok(!('listed' in (lockOf(at.dir).modules[NAME] ?? {})));
  const added = await run(at, 'add', NAME, '--yes');
  assert.equal(added.code, 0, added.out);
  assert.equal(lockOf(at.dir).modules[NAME]?.listed, true);
  // Every check of the list applies: a version the list does not hold is still refused.
  at.registry.push(REPOSITORY, '1.1.0', weather('1.1.0'));
  const unlisted = await run(at, 'add', `${NAME}@1.1.0`, '--yes');
  assert.equal(unlisted.code, 1, unlisted.out);
  assert.match(unlisted.out, /\(MODULE_VERSION_NOT_LISTED\)/);
});

test('a lock file says which modules came from the list', async () => {
  const at = await listed();
  pushOther(at, '1.0.0');
  assert.equal((await run(at, 'add', NAME, '--yes')).code, 0);
  assert.equal((await run(at, 'add', `${at.registry.address}/${OTHER_REPOSITORY}`, '--yes')).code, 0);
  const lock = lockOf(at.dir);
  assert.equal(lock.modules[NAME]?.listed, true);
  assert.ok(lock.modules[OTHER] !== undefined && !('listed' in lock.modules[OTHER]), JSON.stringify(lock.modules[OTHER]));
  await at.list.close();
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-modules-list-checkout-')), 'proj');
  mkdirSync(dir, { recursive: true });
  for (const name of ['lf.yaml', 'lf.lock', 'movements']) cpSync(join(at.dir, name), join(dir, name), { recursive: true });
  const installed = await run({ dir, env: at.env }, 'install', '--frozen');
  assert.equal(installed.code, 0, installed.out);
  for (const name of [NAME, OTHER]) assert.deepEqual(readFileSync(join(dir, 'lf-modules', name, 'module.wasm')), WASM);
});
