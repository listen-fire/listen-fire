// `listen-fire add @scope/name` end to end: the real binary reads the module's
// entry from a modules list in memory (fake_modules_list.ts), then fetches the
// module from the registry the entry names (fake_registry.ts). Each test has a
// fresh project, list, registry and download cache. Nothing reaches the network.

import assert from 'node:assert/strict';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfNow } from './example';
import { entryFor, startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { startFakeRegistry, type FakeRegistry, type PushedEntry } from './fake_registry';
import { lf } from './interactive';

const NAME = '@acme/weather';
const REPOSITORY = 'listen-fire/modules/weather';
const HOST = 'api.weather.example';
const WASM = Buffer.from('\0asm weather component bytes');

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

/** `world()`, with weather 1.0.0 in the registry and listed with the one host it reaches. */
async function listed(): Promise<World> {
  const at = await world();
  at.registry.push(REPOSITORY, '1.0.0', weather('1.0.0'));
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST]));
  return at;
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
  at.registry.push(REPOSITORY, '1.0.0', weather('1.0.0', { reaches: [HOST, 'stats.acme.example'] }));
  at.list.put(NAME, entryFor(at.registry, NAME, [HOST]));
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

test('a host listed in another case is not that host', async () => {
  const at = await world();
  at.registry.push(REPOSITORY, '1.0.0', weather('1.0.0'));
  at.list.put(NAME, entryFor(at.registry, NAME, ['API.weather.example']));
  const refused = await run(at, 'add', NAME, '--yes');
  assert.equal(refused.code, 1, refused.out);
  assert.ok(refused.out.includes(`does not allow: ${HOST}. The entry allows: API.weather.example.`), refused.out);
  assert.match(refused.out, /\(MODULE_HOST_NOT_LISTED\)/);
  nothingAdded(at.dir);
});

test('an older version that fits can still be added by its number', async () => {
  const at = await listed();
  at.registry.push(REPOSITORY, '2.0.0', weather('2.0.0', { reaches: [HOST, 'stats.acme.example'] }));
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
// registry_airtable.test.ts runs a real one with its modules list closed.
test('install, update, check and run work with the list down', async () => {
  const at = await listed();
  const added = await run(at, 'add', NAME, '--yes');
  assert.equal(added.code, 0, added.out);
  at.registry.push(REPOSITORY, '1.0.1', weather('1.0.1'));
  await at.list.close();
  const asked = at.list.requests.length;
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-modules-list-checkout-')), 'proj');
  mkdirSync(dir, { recursive: true });
  for (const name of ['lf.yaml', 'lf.lock', 'movements']) cpSync(join(at.dir, name), join(dir, name), { recursive: true });
  const clean = { dir, env: { ...at.env, LF_MODULES_LIST: 'http://x.example/nonsense' } };
  const installed = await run(clean, 'install', '--frozen');
  assert.equal(installed.code, 0, installed.out);
  assert.deepEqual(readFileSync(join(dir, 'lf-modules', NAME, 'module.wasm')), WASM);
  const updated = await run(clean, 'update');
  assert.equal(updated.code, 0, updated.out);
  assert.match(updated.out, /^@acme\/weather: 1\.0\.0 to 1\.0\.1$/m);
  const checked = await run(clean, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.equal(at.list.requests.length, asked, 'the list was asked nothing more');
});
