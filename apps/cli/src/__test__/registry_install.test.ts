// `listen-fire install` end to end: the real binary against a container registry in
// memory (fake_registry.ts). Each test makes a project with `add`, then copies
// lf.yaml, lf.lock and movements/ into a clean folder, as a checkout of the project
// would hold them, and installs there.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';

import { PROTOCOL_MINOR } from 'engine-contracts';

import { lf as lfNow, lfCommand } from './example';
import { entryFor, startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { startFakeRegistry, type FakeRegistry, type PushedEntry } from './fake_registry';
import { lf } from './interactive';

const REPOSITORY = 'listen-fire/modules/airtable';
const WASM = Buffer.from('\0asm airtable component bytes');
const OTHER_WASM = Buffer.from('\0asm other bytes, pushed under the same tag later');

const sha = (bytes: Buffer): string => `sha256:${createHash('sha256').update(bytes).digest('hex')}`;

function component(wasm: Buffer = WASM, name = '@lf/airtable'): PushedEntry {
  return { manifest: { name, version: '0.14.1', protocol: 2, protocolMinor: 0, runs: 'component', reaches: ['api.airtable.com'] }, wasm };
}

const opened: FakeRegistry[] = [];
// One list for the file: each project points its entries at that test's registry, and the tests run one at a time.
let list: FakeModulesList;
before(async () => {
  list = await startFakeModulesList();
});
after(async () => {
  await Promise.all([...opened.map((r) => r.close()), list.close()]);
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

/** A project that has run `add @lf/airtable` against the fake, whose list also holds the other names these tests add. */
async function added(fake: FakeRegistry): Promise<Project> {
  const parent = mkdtempSync(join(tmpdir(), 'lf-registry-install-'));
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  for (const name of ['@lf/airtable', '@lf/bravo', '@lf/charlie']) list.put(name, entryFor(fake, name, ['api.airtable.com']));
  const project = { dir: join(parent, 'proj'), fake, env: { LF_REGISTRY_BASE: `${fake.address}/listen-fire/modules`, LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(parent, 'cache') } };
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

/** Not `spawnSync`: the fake registry answers from this process, which a blocked loop cannot do. */
function apart(args: string[], at: { dir: string; env: Record<string, string> }): Promise<{ code: number; stdout: string; stderr: string }> {
  const child = spawn(...lfCommand(args), { cwd: at.dir, env: { ...process.env, NODE_NO_WARNINGS: '1', ...at.env } });
  let stdout = '';
  let stderr = '';
  child.stdout.on('data', (chunk) => (stdout += chunk));
  child.stderr.on('data', (chunk) => (stderr += chunk));
  return new Promise((resolve) => child.on('close', (code) => resolve({ code: code ?? -1, stdout, stderr })));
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
  const cache = join(made.dir, '..', 'cache');
  const cached = (): string[] => readdirSync(cache, { recursive: true, encoding: 'utf8' }).sort();
  const cachedBefore = cached();
  const filesBefore = fileRequests(fake).length;
  // Standard output and standard error apart: the line is for the person, so it must not be where a program reads the answer.
  const run = await apart(['install', '--frozen'], { dir: clean.dir, env: { ...clean.env, LF_CACHE_DIR: '', HOME: '', XDG_CACHE_HOME: '' } });
  assert.equal(run.code, 0, `${run.stdout}${run.stderr}`);
  const unlocked = "listen-fire cannot keep other commands out of this project's modules while this one runs, because no cache folder is set to keep its lock in (LF_CACHE_DIR, XDG_CACHE_HOME and HOME are all unset).";
  assert.equal(run.stderr.split('\n').filter((line) => line === unlocked).length, 1, run.stderr);
  assert.ok(!run.stdout.includes('cannot keep other commands'), run.stdout);
  assert.deepEqual(readFileSync(join(clean.dir, 'lf-modules/@lf/airtable/module.wasm')), WASM);
  assert.ok(fileRequests(fake).length > filesBefore, 'the file came from the registry, though the earlier add had cached it');
  assert.deepEqual(cached(), cachedBefore, 'nothing was written to the cache folder');
  assert.deepEqual(readdirSync(clean.dir).sort(), ['.lf', 'lf-modules', 'lf.lock', 'lf.yaml', 'movements'], 'no cache folder was made in the project');
  assert.deepEqual(readdirSync(join(clean.dir, '..')), ['proj'], 'none beside it either');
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
  const files = fileRequests(fake).length;
  const run = await install(clean);
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /REGISTRY_CHECKSUM_MISMATCH/);
  assert.match(run.out, /but lf\.lock names sha256:/);
  assert.equal(existsSync(join(clean.dir, 'lf-modules')), false);
  assert.equal(fileRequests(fake).length, files, 'no file was requested once the entry was known to differ');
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

const RUNS_AIRTABLE = `import { \`@lf/airtable\` as airtable } from adapters
import { my_airtable } from credentials

finance = connect airtable using my_airtable { base: "Finance" }

function review(change: <finance-[:Change]->>) {
  return only(change-[:Record]->)
}

listen to finance-[t:Tables WHERE t.Name == "Expenses"]->-[c:Changes WHERE c.Kind == "created"]-> fire review
`;

function writeSecrets(dir: string): void {
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), 'my_airtable:\n  external: airtable\n  access_token: fake\n  client_id: x\n  client_secret: x\n', { mode: 0o600 });
}

function pinNewerMinor(dir: string): void {
  const manifest = { name: '@lf/airtable', version: '0.14.1', protocol: 2, protocolMinor: PROTOCOL_MINOR + 1, runs: 'component', reaches: ['api.airtable.com'] };
  editLock(dir, (lock) => {
    lock.modules['@lf/airtable'].manifest = manifest;
  });
  writeFileSync(join(dir, 'lf-modules/@lf/airtable/lf-module.json'), JSON.stringify(manifest));
}

test('run refuses a module pinned in lf.lock but not installed', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made);
  writeFileSync(join(clean.dir, 'movements/main.mvt'), RUNS_AIRTABLE);
  writeSecrets(clean.dir);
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

const HOSTILE = 'x\n\u001b[2Kinstalled @lf/airtable 9.9.9';
const HOSTILE_SHOWN = 'x\\u{a}\\u{1b}[2Kinstalled @lf/airtable 9.9.9';

for (const field of ['version', 'digest', 'checksum']) {
  test(`install refuses a lock whose ${field} is not one, prints it escaped, and makes no request`, async () => {
    const fake = await registry();
    fake.push(REPOSITORY, '0.14.1', component());
    const made = await added(fake);
    const clean = checkout(made);
    editLock(clean.dir, (lock) => {
      const pinned = lock.modules['@lf/airtable'];
      assert.ok(pinned !== undefined);
      pinned[field] = HOSTILE;
    });
    const before = fake.requests.length;
    const run = await install(clean);
    assert.equal(run.code, 1, run.out);
    assert.match(run.out, /LOCK_UNREADABLE/);
    assert.ok(run.out.includes(HOSTILE_SHOWN), run.out);
    assert.ok(!run.out.includes(HOSTILE) && !run.out.includes('\u001b'), run.out);
    assert.equal(fake.requests.length, before);
    assert.equal(existsSync(join(clean.dir, 'lf-modules')), false);
  });
}

test('install refuses a lock whose manifest is not the one its registry entry holds, and installs nothing', async () => {
  const fake = await registry();
  const digest = fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made, join(made.dir, '..', 'fresh-cache'));
  editLock(clean.dir, (lock) => {
    const pinned = lock.modules['@lf/airtable'];
    assert.ok(pinned !== undefined);
    pinned.manifest = { ...(typeof pinned.manifest === 'object' ? pinned.manifest : {}), tested: true };
  });
  const run = await install(clean);
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes(
      `lf.lock cannot be read: lf.lock's manifest for @lf/airtable is not the one ${fake.address}/${REPOSITORY} holds at ${digest}. Restore it from version control, or remove it and add the modules again. (LOCK_UNREADABLE)`,
    ),
    run.out,
  );
  assert.equal(existsSync(join(clean.dir, 'lf-modules')), false);
});

for (const [why, edit, said] of [
  ['a component with no checksum', (pinned: Record<string, unknown>) => delete pinned.checksum, '@lf/airtable runs as a component but has no "checksum"'],
  ['a manifest that names another module', (pinned: Record<string, unknown>) => (pinned.manifest = { ...component().manifest, name: '@lf/other' }), 'the manifest for @lf/airtable names @lf/other'],
  ['a manifest of another version', (pinned: Record<string, unknown>) => (pinned.manifest = { ...component().manifest, version: '0.14.2' }), 'the manifest for @lf/airtable says version 0.14.2, not 0.14.1'],
  ['a manifest that is not a module manifest', (pinned: Record<string, unknown>) => (pinned.manifest = { ...component().manifest, runs: 'process' }), 'the manifest for @lf/airtable is not a module manifest'],
] as const) {
  test(`install refuses a lock entry with ${why} before any request`, async () => {
    const fake = await registry();
    fake.push(REPOSITORY, '0.14.1', component());
    const made = await added(fake);
    const clean = checkout(made);
    editLock(clean.dir, (lock) => {
      const pinned = lock.modules['@lf/airtable'];
      assert.ok(pinned !== undefined);
      edit(pinned);
    });
    const before = fake.requests.length;
    const run = await install(clean);
    assert.equal(run.code, 1, run.out);
    assert.ok(run.out.includes(`lf.lock cannot be read: ${said}`), run.out);
    assert.match(run.out, /\(LOCK_UNREADABLE\)$/m);
    assert.equal(fake.requests.length, before);
  });
}

test('install checks a lock entry whose folder already verifies', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const edited = { ...component().manifest, version: '0.14.2' };
  editLock(made.dir, (lock) => {
    const pinned = lock.modules['@lf/airtable'];
    assert.ok(pinned !== undefined);
    pinned.manifest = edited;
  });
  writeFileSync(join(made.dir, 'lf-modules/@lf/airtable/lf-module.json'), JSON.stringify(edited));
  const run = await install(made);
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('lf.lock cannot be read: the manifest for @lf/airtable says version 0.14.2, not 0.14.1'), run.out);
});

test('install refuses a lock that points an @lf/ name at another repository, and makes no request', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  fake.push('acme/airtable', '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made, join(made.dir, '..', 'fresh-cache'));
  editLock(clean.dir, (lock) => {
    const pinned = lock.modules['@lf/airtable'];
    assert.ok(pinned !== undefined);
    pinned.source = `${fake.address}/acme/airtable`;
  });
  const before = fake.requests.length;
  const run = await install(clean);
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes(
      `lf.lock names ${fake.address}/acme/airtable for @lf/airtable, but names under @lf/ come only from ${fake.address}/${REPOSITORY}. If ${fake.address}/acme/airtable is your mirror, set LF_REGISTRY_BASE to the mirror's address. (MODULE_NAME_RESERVED)`,
    ),
    run.out,
  );
  assert.equal(fake.requests.length, before);
  assert.equal(existsSync(join(clean.dir, 'lf-modules')), false);
});

test('a lock written under LF_REGISTRY_BASE installs only while the variable says so', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const unset = checkout(made);
  const before = fake.requests.length;
  const refused = await install({ ...unset, env: { ...unset.env, LF_REGISTRY_BASE: '' } });
  assert.equal(refused.code, 1, refused.out);
  assert.ok(
    refused.out.includes(
      `but names under @lf/ come only from ghcr.io/listen-fire/modules/airtable. If ${fake.address}/${REPOSITORY} is your mirror, set LF_REGISTRY_BASE to the mirror's address. (MODULE_NAME_RESERVED)`,
    ),
    refused.out,
  );
  assert.equal(fake.requests.length, before);
  const set = await install(checkout(made));
  assert.equal(set.code, 0, set.out);
});

test('install refuses a module folder reached through a link, and leaves what the link points at alone', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made);
  const outside = mkdtempSync(join(tmpdir(), 'lf-registry-outside-'));
  mkdirSync(join(outside, 'airtable'));
  writeFileSync(join(outside, 'airtable/keep.txt'), 'mine');
  mkdirSync(join(clean.dir, 'lf-modules'));
  symlinkSync(outside, join(clean.dir, 'lf-modules/@lf'));
  const run = await install(clean);
  assert.notEqual(run.code, 0, run.out);
  assert.ok(
    run.out.includes('lf-modules/@lf is a link. listen-fire reads and writes modules only in real folders under lf-modules/. Remove the link, then run listen-fire install. (MODULE_FOLDER_LINKED)'),
    run.out,
  );
  assert.deepEqual(readdirSync(outside), ['airtable']);
  assert.deepEqual(readdirSync(join(outside, 'airtable')), ['keep.txt']);
  assert.equal(readFileSync(join(outside, 'airtable/keep.txt'), 'utf8'), 'mine');
  assert.match(lfNow(clean.dir, 'check').out, /\(MODULE_FOLDER_LINKED\)$/m);
});

test('install --frozen leaves .gitignore as it was', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made);
  writeFileSync(join(clean.dir, '.gitignore'), 'node_modules/');
  const run = await install(clean, '--frozen');
  assert.equal(run.code, 0, run.out);
  assert.equal(readFileSync(join(clean.dir, '.gitignore'), 'utf8'), 'node_modules/');
});

test('install says .gitignore was left alone even when a later step fails', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  const clean = checkout(made);
  // An entry that is not in the form this listen-fire writes makes install rewrite lf.lock, which the folder below refuses.
  editLock(clean.dir, () => {}, 4);
  mkdirSync(join(clean.dir, 'lf.lock.partial'));
  writeFileSync(join(clean.dir, 'lf.lock.partial', 'keep.txt'), 'in the way');
  const outside = join(mkdtempSync(join(tmpdir(), 'lf-registry-outside-')), 'own.txt');
  writeFileSync(outside, 'mine');
  symlinkSync(outside, join(clean.dir, '.gitignore'));
  const run = await install(clean);
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(LOCK_NOT_WRITTEN\)/);
  assert.match(run.out, /^\.gitignore was not changed \(it is a link\)\. Add lf-modules\/ to it yourself\.$/m);
  assert.equal(readFileSync(outside, 'utf8'), 'mine');
});

test('install with other arguments prints its usage', async () => {
  const fake = await registry();
  const run = await install({ dir: mkdtempSync(join(tmpdir(), 'lf-registry-install-')), fake, env: {} }, '@lf/airtable');
  assert.equal(run.code, 2, run.out);
  assert.match(run.out, /^usage: listen-fire install \[--frozen\]$/m);
});

test('install --frozen removes a folder lf.lock does not name', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  mkdirSync(join(made.dir, 'lf-modules/@acme/stray'), { recursive: true });
  const run = await install(made, '--frozen');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^removed lf-modules\/@acme\/stray$/m);
  assert.equal(existsSync(join(made.dir, 'lf-modules/@acme')), false);
});

test('a failure partway removes nothing', async () => {
  const fake = await registry();
  const digests = new Map<string, string>();
  for (const name of ['airtable', 'bravo', 'charlie']) {
    digests.set(name, fake.push(`listen-fire/modules/${name}`, '0.14.1', component(Buffer.from(`\0asm ${name}`), `@lf/${name}`)));
  }
  const made = await added(fake);
  for (const name of ['bravo', 'charlie']) {
    const run = await lf(made.dir, ['add', `@lf/${name}`, '--yes'], { env: made.env }).done;
    assert.equal(run.code, 0, run.out);
  }
  const clean = checkout(made, join(made.dir, '..', 'fresh-cache'));
  mkdirSync(join(clean.dir, 'lf-modules/@acme/stray'), { recursive: true });
  const bravo = digests.get('bravo');
  assert.ok(bravo !== undefined);
  fake.serveInstead(bravo, component(OTHER_WASM, '@lf/bravo'));
  const run = await install(clean);
  assert.notEqual(run.code, 0, run.out);
  assert.match(run.out, /^@lf\/airtable 0\.14\.1: installed$/m);
  assert.doesNotMatch(run.out, /@lf\/charlie 0\.14\.1/);
  assert.ok(existsSync(join(clean.dir, 'lf-modules/@acme/stray')), 'nothing is removed unless every module succeeded');
});

test('install asks the registry lf.lock names for a manifest another registry put in the cache', async () => {
  const a = await registry();
  const b = await registry();
  b.push(REPOSITORY, '0.14.1', component());
  const fromB = await added(b);
  const clean = checkout(fromB);
  editLock(clean.dir, (lock) => {
    const pinned = lock.modules['@lf/airtable'];
    assert.ok(pinned !== undefined);
    pinned.source = `${a.address}/${REPOSITORY}`;
  });
  const digest = JSON.parse(lockText(clean.dir)).modules['@lf/airtable'].digest;
  const run = await install({ ...clean, fake: a, env: { ...clean.env, LF_REGISTRY_BASE: `${a.address}/listen-fire/modules` } });
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes(`the registry at ${a.address} has no ${REPOSITORY} at ${digest}. Check the module's name and version. (REGISTRY_NOT_FOUND)`), run.out);
  assert.ok(a.requests.some((r) => r.path === `/v2/${REPOSITORY}/manifests/${digest}`), JSON.stringify(a.requests));
  assert.equal(existsSync(join(clean.dir, 'lf-modules')), false);
});

test('run refuses an installed module that needs a newer adapter protocol', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  pinNewerMinor(made.dir);
  writeFileSync(join(made.dir, 'movements/main.mvt'), RUNS_AIRTABLE);
  writeSecrets(made.dir);
  const before = fake.requests.length;
  const run = await lf(made.dir, ['run', 'main'], { env: made.env }).done;
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes(`needs adapter protocol 2.${PROTOCOL_MINOR + 1}. This listen-fire speaks 2.0 to 2.${PROTOCOL_MINOR}.`), run.out);
  assert.match(run.out, /\(MODULE_PROTOCOL_UNSPOKEN\)/);
  assert.equal(fake.requests.length, before);
});

test('install refuses a pinned module this listen-fire cannot speak, and fetches nothing', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const made = await added(fake);
  pinNewerMinor(made.dir);
  const wasm = readFileSync(join(made.dir, 'lf-modules/@lf/airtable/module.wasm'));
  const before = fake.requests.length;
  const run = await install(made);
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(MODULE_PROTOCOL_UNSPOKEN\)/);
  assert.equal(fake.requests.length, before, 'no request: the refusal comes before any fetch');
  assert.deepEqual(readFileSync(join(made.dir, 'lf-modules/@lf/airtable/module.wasm')), wasm);
  const clean = checkout(made);
  const fresh = await install(clean);
  assert.equal(fresh.code, 1, fresh.out);
  assert.equal(fake.requests.length, before, 'a checkout with no lf-modules/ fetches nothing either');
  assert.equal(existsSync(join(clean.dir, 'lf-modules')), false);
});

test('install refuses an lf.lock that is a link, and writes nothing through it', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component());
  const clean = checkout(await added(fake));
  const elsewhere = join(mkdtempSync(join(tmpdir(), 'lf-registry-outside-')), 'lf.lock');
  renameSync(join(clean.dir, 'lf.lock'), elsewhere);
  symlinkSync(elsewhere, join(clean.dir, 'lf.lock'));
  const before = readFileSync(elsewhere, 'utf8');
  const run = await install(clean);
  assert.notEqual(run.code, 0, run.out);
  assert.ok(run.out.includes('it is a link, and listen-fire reads lf.lock only as a real file'), run.out);
  assert.ok(run.out.includes('(LOCK_UNREADABLE)'), run.out);
  assert.equal(readFileSync(elsewhere, 'utf8'), before);
  assert.equal(existsSync(join(clean.dir, 'lf-modules')), false);
});
