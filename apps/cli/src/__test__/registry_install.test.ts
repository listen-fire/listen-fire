// `listen-fire install` end to end: the real binary against a container registry in
// memory (fake_registry.ts). Each test makes a project with `add`, then copies
// lf.yaml, lf.lock and movements/ into a clean folder, as a checkout of the project
// would hold them, and installs there.

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfNow } from './example';
import { startFakeRegistry, type FakeRegistry, type PushedEntry } from './fake_registry';
import { lf } from './interactive';

const REPOSITORY = 'listen-fire/modules/airtable';
const WASM = Buffer.from('\0asm airtable component bytes');
const OTHER_WASM = Buffer.from('\0asm other bytes, pushed under the same tag later');

const sha = (bytes: Buffer): string => `sha256:${createHash('sha256').update(bytes).digest('hex')}`;

function component(wasm: Buffer = WASM): PushedEntry {
  return { manifest: { name: '@lf/airtable', version: '0.14.1', protocol: 2, protocolMinor: 0, runs: 'component', reaches: ['api.airtable.com'] }, wasm };
}

const opened: FakeRegistry[] = [];
after(async () => {
  await Promise.all(opened.map((r) => r.close()));
});

async function registry(): Promise<FakeRegistry> {
  const started = await startFakeRegistry();
  opened.push(started);
  return started;
}

interface Project {
  dir: string;
  env: Record<string, string>;
  fake: FakeRegistry;
}

/** A project that has run `add @lf/airtable` against the fake. */
async function added(fake: FakeRegistry): Promise<Project> {
  const parent = mkdtempSync(join(tmpdir(), 'lf-registry-install-'));
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  const project = { dir: join(parent, 'proj'), fake, env: { LF_REGISTRY_BASE: `${fake.address}/listen-fire/modules`, LF_CACHE_DIR: join(parent, 'cache') } };
  const run = await lf(project.dir, ['add', '@lf/airtable', '--yes'], { env: project.env }).done;
  assert.equal(run.code, 0, run.out);
  return project;
}

/** A checkout of `from`: what version control holds, with no lf-modules/. */
function checkout(from: Project, cache = join(from.dir, '..', 'cache')): Project {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-registry-checkout-')), 'proj');
  mkdirSync(dir, { recursive: true });
  for (const name of ['lf.yaml', 'lf.lock', 'movements']) cpSync(join(from.dir, name), join(dir, name), { recursive: true });
  return { dir, fake: from.fake, env: { ...from.env, LF_CACHE_DIR: cache } };
}

async function install(at: Project, ...args: string[]): Promise<{ code: number; out: string }> {
  return lf(at.dir, ['install', ...args], { env: at.env }).done;
}

function fileRequests(fake: FakeRegistry): string[] {
  return fake.requests.filter((r) => r.path.includes('/blobs/') || r.path.startsWith('/hop/')).map((r) => r.path);
}

function lockText(dir: string): string {
  return readFileSync(join(dir, 'lf.lock'), 'utf8');
}

function editLock(dir: string, edit: (lock: { modules: Record<string, Record<string, unknown>> }) => void, indent = 2): void {
  const lock = JSON.parse(lockText(dir));
  edit(lock);
  writeFileSync(join(dir, 'lf.lock'), `${JSON.stringify(lock, null, indent)}\n`);
}

test('install --frozen rebuilds the folder from lf.lock', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made);
  const run = await install(clean, '--frozen');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^@lf\/airtable 0\.14\.1: installed$/m);
  for (const file of ['module.wasm', 'lf-module.json']) {
    assert.deepEqual(readFileSync(join(clean.dir, 'lf-modules/@lf/airtable', file)), readFileSync(join(made.dir, 'lf-modules/@lf/airtable', file)));
  }
  const again = await install(clean, '--frozen');
  assert.equal(again.code, 0, again.out);
  assert.match(again.out, /^@lf\/airtable 0\.14\.1: already installed$/m);
});

test('install fetches what lf.lock pins even after the tag moved', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  fake.push(REPOSITORY, '0.14.1', component(OTHER_WASM));
  const clean = checkout(made, join(made.dir, '..', 'fresh-cache'));
  const before = fake.requests.length;
  const run = await install(clean, '--frozen');
  assert.equal(run.code, 0, run.out);
  assert.deepEqual(readFileSync(join(clean.dir, 'lf-modules/@lf/airtable/module.wasm')), WASM);
  const manifests = fake.requests.slice(before).filter((r) => r.path.includes('/manifests/')).map((r) => r.path);
  assert.ok(manifests.length > 0 && manifests.every((path) => path.includes('/manifests/sha256:')), manifests.join(', '));
});

test('install works offline from the cache', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const first = checkout(made);
  assert.equal((await install(first, '--frozen')).code, 0);
  await fake.close();
  const second = checkout(made);
  const run = await install(second, '--frozen');
  assert.equal(run.code, 0, run.out);
  assert.deepEqual(readFileSync(join(second.dir, 'lf-modules/@lf/airtable/module.wasm')), WASM);
});

test('install from a warm cache makes no file request', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const before = fileRequests(fake).length;
  const run = await install(checkout(made), '--frozen');
  assert.equal(run.code, 0, run.out);
  assert.equal(fileRequests(fake).length, before);
});

test('a corrupted cache file is fetched again and replaced', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const cache = join(made.dir, '..', 'cache');
  const cached = join(cache, 'registry/sha256', sha(WASM).slice('sha256:'.length));
  assert.ok(existsSync(cached), 'the file is cached');
  writeFileSync(cached, 'garbage');
  const before = fileRequests(fake).length;
  const clean = checkout(made);
  const run = await install(clean, '--frozen');
  assert.equal(run.code, 0, run.out);
  assert.ok(fileRequests(fake).length > before, 'fetched again');
  assert.deepEqual(readFileSync(join(clean.dir, 'lf-modules/@lf/airtable/module.wasm')), WASM);
  assert.deepEqual(readFileSync(cached), WASM);
});

test('install works with no cache folder', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made);
  const run = await install({ ...clean, env: { ...clean.env, LF_CACHE_DIR: '', HOME: '', XDG_CACHE_HOME: '' } }, '--frozen');
  assert.equal(run.code, 0, run.out);
  assert.deepEqual(readFileSync(join(clean.dir, 'lf-modules/@lf/airtable/module.wasm')), WASM);
});

test('install refuses a file whose checksum differs from lf.lock', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made, join(made.dir, '..', 'fresh-cache'));
  const edited = sha(OTHER_WASM);
  editLock(clean.dir, (lock) => {
    const pinned = lock.modules['@lf/airtable'];
    assert.ok(pinned !== undefined);
    pinned.checksum = edited;
  });
  const before = fileRequests(fake).length;
  const run = await install(clean);
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /REGISTRY_CHECKSUM_MISMATCH/);
  assert.ok(run.out.includes(`but lf.lock names sha256:${edited.slice('sha256:'.length, 'sha256:'.length + 12)}`), run.out);
  assert.equal(existsSync(join(clean.dir, 'lf-modules')), false, 'no folder is left');
  assert.equal(fileRequests(fake).length, before, 'no file was requested');
});

test('install refuses an entry by digest whose bytes differ, naming lf.lock', async () => {
  const fake = await registry();
  const digest = fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made, join(made.dir, '..', 'fresh-cache'));
  fake.serveInstead(digest, component(OTHER_WASM));
  const run = await install(clean);
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /REGISTRY_CHECKSUM_MISMATCH/);
  assert.match(run.out, /but lf\.lock names sha256:/);
  assert.equal(existsSync(join(clean.dir, 'lf-modules')), false);
});

test('install --frozen refuses a lock file it would rewrite', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made);
  editLock(clean.dir, () => {}, 4);
  const written = lockText(clean.dir);
  const frozen = await install(clean, '--frozen');
  assert.equal(frozen.code, 1, frozen.out);
  assert.match(frozen.out, /lf\.lock would change: it is not in the form this listen-fire writes\. install --frozen changes nothing\. Run listen-fire install, check the change, and commit lf\.lock\. \(LOCK_WOULD_CHANGE\)/);
  assert.equal(lockText(clean.dir), written);
  const plain = await install(clean);
  assert.equal(plain.code, 0, plain.out);
  assert.equal(lockText(clean.dir), lockText(made.dir));
});

test('install refuses an unknown lock format', async () => {
  const fake = await registry();
  const parent = mkdtempSync(join(tmpdir(), 'lf-registry-install-'));
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  const dir = join(parent, 'proj');
  writeFileSync(join(dir, 'lf.lock'), '{"lockVersion": 2, "modules": {}}\n');
  const run = await install({ dir, fake, env: {} });
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /LOCK_FORMAT_UNKNOWN/);
});

test('install without lf.lock says to add a module', async () => {
  const fake = await registry();
  const parent = mkdtempSync(join(tmpdir(), 'lf-registry-install-'));
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  const run = await install({ dir: join(parent, 'proj'), fake, env: {} });
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /there is no lf\.lock in .*proj\. Add a module first: listen-fire add <module> \(LOCK_MISSING\)/);
});

test('install removes a folder lf.lock does not name', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  mkdirSync(join(made.dir, 'lf-modules/@acme/stray'), { recursive: true });
  writeFileSync(join(made.dir, 'lf-modules/@acme/stray/lf-module.json'), '{}');
  const run = await install(made);
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^@lf\/airtable 0\.14\.1: already installed$/m);
  assert.match(run.out, /^removed lf-modules\/@acme\/stray$/m);
  assert.equal(existsSync(join(made.dir, 'lf-modules/@acme')), false);
});

test('a half written folder from an interrupted install is ignored and replaced', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made);
  mkdirSync(join(clean.dir, 'lf-modules/.partial-abc'), { recursive: true });
  mkdirSync(join(clean.dir, 'lf-modules/@lf/airtable'), { recursive: true });
  const check = lfNow(clean.dir, 'check', '--json');
  assert.ok(check.out.includes('MODULE_NOT_INSTALLED'), check.out);
  const run = await install(clean, '--frozen');
  assert.equal(run.code, 0, run.out);
  assert.equal(existsSync(join(clean.dir, 'lf-modules/.partial-abc')), false);
  assert.deepEqual(readFileSync(join(clean.dir, 'lf-modules/@lf/airtable/module.wasm')), WASM);
});

test('run refuses a module pinned in lf.lock but not installed', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made);
  writeFileSync(
    join(clean.dir, 'movements/main.mvt'),
    `import { \`@lf/airtable\` as airtable } from adapters
import { my_airtable } from credentials

finance = connect airtable using my_airtable { base: "Finance" }

function review(change: <finance-[:Change]->>) {
  return only(change-[:Record]->)
}

listen to finance-[t:Tables WHERE t.Name == "Expenses"]->-[c:Changes WHERE c.Kind == "created"]-> fire review
`,
  );
  mkdirSync(join(clean.dir, '.lf'), { recursive: true });
  writeFileSync(join(clean.dir, '.lf/secrets.yaml'), 'my_airtable:\n  external: airtable\n  access_token: fake\n  client_id: x\n  client_secret: x\n', { mode: 0o600 });
  const before = fake.requests.length;
  const run = await lf(clean.dir, ['run', 'main'], { env: clean.env }).done;
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /MODULE_NOT_INSTALLED/);
  assert.match(run.out, /listen-fire install/);
  assert.equal(fake.requests.length, before, 'no request during the run');
});

test('install --json is refused by name', async () => {
  const fake = await registry();
  const run = await install({ dir: mkdtempSync(join(tmpdir(), 'lf-registry-install-')), fake, env: {} }, '--json');
  assert.notEqual(run.code, 0, run.out);
  assert.match(run.out, /listen-fire install has no --json form yet\. Leave out --json; an agent reads lf\.lock\./);
});

for (const [why, source] of [
  ['a host that hides another', '127.0.0.1:1@evil.example/x'],
  ['a path that climbs', 'ghcr.io/acme/../etc'],
]) {
  test(`install refuses a lock whose source is ${why}, and makes no request`, async () => {
    const fake = await registry();
    fake.push(REPOSITORY, '0.14.1', component());
    const made = await added(fake);
    const clean = checkout(made);
    editLock(clean.dir, (lock) => {
      const pinned = lock.modules['@lf/airtable'];
      assert.ok(pinned !== undefined);
      pinned.source = source;
    });
    const before = fake.requests.length;
    const run = await install(clean);
    assert.equal(run.code, 1, run.out);
    assert.match(run.out, /LOCK_UNREADABLE|REGISTRY_ADDRESS_INVALID/);
    assert.equal(fake.requests.length, before);
    assert.equal(existsSync(join(clean.dir, 'lf-modules')), false);
  });
}
