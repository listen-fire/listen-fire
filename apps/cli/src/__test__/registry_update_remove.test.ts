// `listen-fire update` and `listen-fire remove` end to end: the real binary against a
// container registry in memory (fake_registry.ts). Each test makes a project with `add`,
// then moves the registry on and updates or removes.

import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { after, before, test } from 'node:test';
import { PROTOCOL_MINOR } from 'engine-contracts';

import { lf as lfNow, lfCommand } from './example';
import { startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { startFakeRegistry, type FakeRegistry, type PushedEntry } from './fake_registry';
import { lf } from './interactive';

// A worktree's listen-fire may be the main checkout's, so the bundled modules this tree holds are named.
const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');

const REPOSITORY = 'listen-fire/modules/airtable';
const OTHER_REPOSITORY = 'listen-fire/modules/other';
const CRM_REPOSITORY = 'acme/crm';

const sha = (bytes: Buffer): string => `sha256:${createHash('sha256').update(bytes).digest('hex')}`;
const wasmOf = (version: string): Buffer => Buffer.from(`\0asm airtable component bytes ${version}`);

function component(version: string, fields: Record<string, unknown> = {}, name = '@lf/airtable'): PushedEntry {
  return { manifest: { name, version, protocol: 2, protocolMinor: 0, runs: 'component', reaches: ['api.airtable.com'], ...fields }, wasm: wasmOf(`${name} ${version}`) };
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

function project(fake: FakeRegistry): Project {
  const parent = mkdtempSync(join(tmpdir(), 'lf-registry-update-'));
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  for (const name of ['@lf/airtable', '@lf/other', '@lf/nonesuch']) list.follow(name, fake, ['api.airtable.com']);
  return { dir: join(parent, 'proj'), fake, env: { LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(parent, 'cache') } };
}

async function add(at: Project, asked: string): Promise<void> {
  const run = await lf(at.dir, ['add', asked, '--yes'], { env: at.env }).done;
  assert.equal(run.code, 0, run.out);
}

/** A project that has run `add @lf/airtable` with no version, against a registry holding `version`. */
async function added(fake: FakeRegistry, version = '0.14.0'): Promise<Project> {
  fake.push(REPOSITORY, version, component(version));
  const at = project(fake);
  await add(at, '@lf/airtable');
  return at;
}

async function update(at: Project, ...args: string[]): Promise<{ code: number; out: string }> {
  return lf(at.dir, ['update', ...args], { env: at.env }).done;
}

async function remove(at: Project, ...args: string[]): Promise<{ code: number; out: string }> {
  return lf(at.dir, ['remove', ...args], { env: at.env }).done;
}

/** Runs the command UPDATE_NEW_HOSTS advises, as a person would type it, and expects it to add the version. */
async function runAdvice(at: Project, out: string): Promise<{ code: number; out: string }> {
  const advised = /To take it, run listen-fire (add \S+), which shows what it may reach and asks\./.exec(out)?.[1];
  assert.ok(advised !== undefined, out);
  const taken = await lf(at.dir, advised.split(' '), { env: at.env }).done;
  assert.equal(taken.code, 0, taken.out);
  return taken;
}

function fileRequests(fake: FakeRegistry): string[] {
  return fake.requests.filter((r) => r.path.includes('/blobs/') || r.path.startsWith('/hop/')).map((r) => r.path);
}

function lockText(dir: string): string {
  return readFileSync(join(dir, 'lf.lock'), 'utf8');
}

function lockOf(dir: string): { modules: Record<string, Record<string, unknown>> } {
  return JSON.parse(lockText(dir));
}

function lockedVersion(dir: string, name = '@lf/airtable'): unknown {
  return lockOf(dir).modules[name]?.version;
}

test('update moves a module to the newest version in its range', async () => {
  const fake = await registry();
  const at = await added(fake);
  assert.equal(lockOf(at.dir).modules['@lf/airtable']?.range, '0.14');
  fake.push(REPOSITORY, '0.14.3', component('0.14.3'));
  fake.push(REPOSITORY, '0.15.0', component('0.15.0'));
  const run = await update(at);
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^@lf\/airtable: 0\.14\.0 to 0\.14\.3$/m);
  const pinned = lockOf(at.dir).modules['@lf/airtable'];
  assert.equal(pinned?.version, '0.14.3');
  assert.equal(pinned?.range, '0.14');
  assert.equal(pinned?.checksum, sha(wasmOf('@lf/airtable 0.14.3')));
  assert.deepEqual(readFileSync(join(at.dir, 'lf-modules/@lf/airtable/module.wasm')), wasmOf('@lf/airtable 0.14.3'));
  assert.equal(JSON.parse(readFileSync(join(at.dir, 'lf-modules/@lf/airtable/lf-module.json'), 'utf8')).version, '0.14.3');
  assert.equal(lfNow(at.dir, 'check').code, 0);
});

test('update does not say a module moved when lf.lock could not be written', async () => {
  const fake = await registry();
  const at = await added(fake);
  fake.push(REPOSITORY, '0.14.3', component('0.14.3'));
  mkdirSync(join(at.dir, 'lf.lock.partial'));
  writeFileSync(join(at.dir, 'lf.lock.partial', 'keep.txt'), 'in the way');
  const before = lockText(at.dir);
  const run = await update(at);
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(LOCK_NOT_WRITTEN\)/);
  assert.doesNotMatch(run.out, /^@lf\/airtable: 0\.14\.0 to 0\.14\.3$/m);
  assert.equal(lockText(at.dir), before);
});

test('update with nothing newer says so', async () => {
  const fake = await registry();
  const at = await added(fake, '0.14.3');
  const before = lockText(at.dir);
  const run = await update(at);
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^@lf\/airtable: 0\.14\.3, the newest in 0\.14$/m);
  assert.doesNotMatch(run.out, /Left as it is/);
  assert.equal(lockText(at.dir), before);
});

test('update of a version the modules list no longer holds says what it holds and leaves the module', async () => {
  const fake = await registry();
  const at = await added(fake, '0.14.3');
  const lock = lockOf(at.dir);
  const entry = lock.modules['@lf/airtable'];
  assert.ok(entry !== undefined);
  entry.version = '0.14.5';
  entry.manifest = { ...(typeof entry.manifest === 'object' ? entry.manifest : {}), version: '0.14.5' };
  writeFileSync(join(at.dir, 'lf.lock'), `${JSON.stringify(lock, null, 2)}\n`);
  const before = lockText(at.dir);
  const files = fileRequests(fake).length;
  const run = await update(at);
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^@lf\/airtable: 0\.14\.5, and the modules list's newest in 0\.14 is 0\.14\.3\. Left as it is\.$/m);
  assert.doesNotMatch(run.out, /the newest in 0\.14$/m);
  assert.equal(lockText(at.dir), before);
  assert.equal(fileRequests(fake).length, files);
});

test('update --dry-run changes nothing', async () => {
  const fake = await registry();
  const at = await added(fake);
  fake.push(REPOSITORY, '0.14.3', component('0.14.3'));
  const before = lockText(at.dir);
  const files = fileRequests(fake).length;
  const run = await update(at, '--dry-run');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^@lf\/airtable: would go from 0\.14\.0 to 0\.14\.3$/m);
  assert.equal(lockText(at.dir), before);
  assert.deepEqual(readFileSync(join(at.dir, 'lf-modules/@lf/airtable/module.wasm')), wasmOf('@lf/airtable 0.14.0'));
  assert.equal(fileRequests(fake).length, files, 'no file fetched');
});

test('update stops at a version that reaches a new host', async () => {
  const fake = await registry();
  const at = await added(fake, '0.14.3');
  // The list allows the new host, so what stops the update is that the version held could not reach it.
  list.follow('@lf/airtable', fake, ['api.airtable.com', 'api2.airtable.com']);
  fake.push(REPOSITORY, '0.14.4', component('0.14.4', { reaches: ['api.airtable.com', 'api2.airtable.com'] }));
  const before = lockText(at.dir);
  const run = await update(at);
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes(
      '@lf/airtable 0.14.4 may send requests to hosts 0.14.3 could not: api2.airtable.com. It was not updated. To take it, run listen-fire add @lf/airtable@0.14.4, which shows what it may reach and asks. (UPDATE_NEW_HOSTS)',
    ),
    run.out,
  );
  assert.equal(lockText(at.dir), before);
  assert.equal(lockedVersion(at.dir), '0.14.3');
  const taken = await runAdvice(at, run.out);
  assert.ok(taken.out.includes('It may send requests to: api.airtable.com, api2.airtable.com'), taken.out);
  assert.equal(lockedVersion(at.dir), '0.14.4');
});

test('an update to a version that reaches any host is refused', async () => {
  const fake = await registry();
  const at = await added(fake, '0.14.3');
  const why = 'Airtable answers an attachment with a link on a host its documentation does not name.';
  list.follow('@lf/airtable', fake, ['api.airtable.com'], { reachesAnyHost: why });
  fake.push(REPOSITORY, '0.14.4', component('0.14.4', { reachesAnyHost: why }));
  const before = lockText(at.dir);
  const run = await update(at);
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes(
      '@lf/airtable 0.14.4 may send requests to any host; 0.14.3 could not. It was not updated. To take it, run listen-fire add @lf/airtable@0.14.4, which shows what it may reach and asks. (UPDATE_NEW_HOSTS)',
    ),
    run.out,
  );
  assert.equal(lockText(at.dir), before);
  assert.deepEqual(fileRequests(fake).filter((path) => path.includes('0.14.4')), []);
  const taken = await runAdvice(at, run.out);
  assert.ok(taken.out.includes(`It may send requests to any host. The module says why: "${why}"\nIt names: api.airtable.com`), taken.out);
  assert.equal(lockedVersion(at.dir), '0.14.4');
  assert.equal((lockOf(at.dir).modules['@lf/airtable']?.manifest as Record<string, unknown> | undefined)?.reachesAnyHost, why);
});

test('an update to a version that names a credential field for its address, or another one, is refused until it is added again', async () => {
  const fake = await registry();
  const at = await added(fake, '0.14.3');
  list.follow('@lf/airtable', fake, ['api.airtable.com']);
  fake.push(REPOSITORY, '0.14.4', component('0.14.4', { addressField: 'url' }));
  const before = lockText(at.dir);
  const run = await update(at);
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes(
      '@lf/airtable 0.14.4 may send requests to the address in its credential field "url"; 0.14.3 lent it none. It was not updated. To take it, run listen-fire add @lf/airtable@0.14.4, which shows what it may reach and asks. (UPDATE_NEW_HOSTS)',
    ),
    run.out,
  );
  assert.equal(lockText(at.dir), before);
  assert.deepEqual(fileRequests(fake).filter((path) => path.includes('0.14.4')), []);
  const taken = await runAdvice(at, run.out);
  assert.ok(taken.out.includes('It may also send requests to the address you give in its credential field "url", over that address\'s own scheme and port, in the calls made with that credential, and to an address you give at listen-fire connect --base-url.'), taken.out);
  assert.equal((lockOf(at.dir).modules['@lf/airtable']?.manifest as Record<string, unknown> | undefined)?.addressField, 'url');

});

test('an update to a version that names another credential field for its address is refused until it is added again', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.4', component('0.14.4', { addressField: 'url' }));
  const at = project(fake);
  list.follow('@lf/airtable', fake, ['api.airtable.com']);
  await add(at, '@lf/airtable');
  fake.push(REPOSITORY, '0.14.5', component('0.14.5', { addressField: 'server' }));
  const moved = await update(at);
  assert.equal(moved.code, 1, moved.out);
  assert.ok(moved.out.includes('@lf/airtable 0.14.5 may send requests to the address in its credential field "server"; 0.14.4 was lent the one in "url". It was not updated.'), moved.out);
  assert.equal(lockedVersion(at.dir), '0.14.4');
});

test('an update to a version that no longer names an address field goes ahead and says the address is no longer lent', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.4', component('0.14.4', { addressField: 'url' }));
  const at = project(fake);
  list.follow('@lf/airtable', fake, ['api.airtable.com']);
  await add(at, '@lf/airtable');
  fake.push(REPOSITORY, '0.14.5', component('0.14.5'));
  const moved = await update(at);
  assert.equal(moved.code, 0, moved.out);
  assert.ok(moved.out.includes('@lf/airtable 0.14.5 no longer reaches the address in its credential field "url"; 0.14.4 did.'), moved.out);
  assert.equal(lockedVersion(at.dir), '0.14.5');
  assert.equal((lockOf(at.dir).modules['@lf/airtable']?.manifest as Record<string, unknown> | undefined)?.addressField, undefined);
});

test('an update whose reason for reaching any host changed goes ahead and prints both sentences escaped', async () => {
  const fake = await registry();
  const held = 'Airtable answers an attachment with a link on a host its documentation does not name.';
  const changed = 'Airtable now answers with a link on a host it does not name.\u001b[2K‮';
  fake.push(REPOSITORY, '0.14.3', component('0.14.3', { reachesAnyHost: held }));
  const at = project(fake);
  list.follow('@lf/airtable', fake, ['api.airtable.com'], { reachesAnyHost: held });
  await add(at, '@lf/airtable');
  list.follow('@lf/airtable', fake, ['api.airtable.com'], { reachesAnyHost: changed });
  fake.push(REPOSITORY, '0.14.4', component('0.14.4', { reachesAnyHost: changed }));
  const run = await update(at);
  assert.equal(run.code, 0, run.out);
  assert.ok(
    run.out.includes(
      `@lf/airtable: 0.14.4 gives another reason than 0.14.3 for sending requests to any host. 0.14.3 said: "${held}" 0.14.4 says: "Airtable now answers with a link on a host it does not name.\\u{1b}[2K\\u{202e}"`,
    ),
    run.out,
  );
  assert.ok(!run.out.includes('\u001b'), 'nothing of the sentence reaches the screen unescaped');
  assert.equal(lockedVersion(at.dir), '0.14.4');
});

test('update of a module added by its address advises adding that address at the new version', async () => {
  const fake = await registry();
  // A name the list does not hold, so only its address can add it.
  fake.push(CRM_REPOSITORY, '1.0.0', component('1.0.0', {}, '@acme/crm'));
  const at = project(fake);
  const address = `${fake.address}/${CRM_REPOSITORY}`;
  await add(at, address);
  fake.push(CRM_REPOSITORY, '1.1.0', component('1.1.0', { reaches: ['api.airtable.com', 'api2.airtable.com'] }, '@acme/crm'));
  const before = lockText(at.dir);
  const run = await update(at);
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes(
      `@acme/crm 1.1.0 may send requests to hosts 1.0.0 could not: api2.airtable.com. It was not updated. To take it, run listen-fire add ${address}@1.1.0, which shows what it may reach and asks. (UPDATE_NEW_HOSTS)`,
    ),
    run.out,
  );
  assert.equal(lockText(at.dir), before);
  const taken = await runAdvice(at, run.out);
  assert.ok(taken.out.includes('It may send requests to: api.airtable.com, api2.airtable.com'), taken.out);
  assert.equal(lockedVersion(at.dir, '@acme/crm'), '1.1.0');
});

test('update stops at a version whose protocol this listen-fire does not speak', async () => {
  const fake = await registry();
  const at = await added(fake, '0.14.3');
  fake.push(REPOSITORY, '0.14.4', component('0.14.4', { protocolMinor: PROTOCOL_MINOR + 1 }));
  const files = fileRequests(fake).length;
  const run = await update(at);
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('(MODULE_PROTOCOL_UNSPOKEN)'), run.out);
  assert.ok(run.out.includes(`speaks 2.0 to 2.${PROTOCOL_MINOR}`), run.out);
  assert.equal(lockedVersion(at.dir), '0.14.3');
  assert.equal(fileRequests(fake).length, files, 'no file request for 0.14.4');
});

test('update of an exact pin never moves it', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.0', component('0.14.0'));
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = project(fake);
  await add(at, '@lf/airtable@0.14.0');
  const before = lockText(at.dir);
  const run = await update(at);
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^@lf\/airtable: 0\.14\.0, the newest in 0\.14\.0$/m);
  assert.equal(lockText(at.dir), before);
});

test('update of a module not in lf.lock is refused', async () => {
  const fake = await registry();
  const at = await added(fake);
  const before = lockText(at.dir);
  const run = await update(at, '@acme/crm');
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('@acme/crm is not in lf.lock. (MODULE_NOT_IN_LOCK)'), run.out);
  assert.equal(lockText(at.dir), before);
});

test('update of two modules where one stops moves the other and exits 1', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.0', component('0.14.0'));
  fake.push(OTHER_REPOSITORY, '0.3.0', component('0.3.0', {}, '@lf/other'));
  const at = project(fake);
  await add(at, '@lf/airtable');
  await add(at, '@lf/other');
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  fake.push(OTHER_REPOSITORY, '0.3.1', component('0.3.1', { reaches: ['api.airtable.com', 'elsewhere.example.com'] }, '@lf/other'));
  list.follow('@lf/other', fake, ['api.airtable.com', 'elsewhere.example.com']);
  const run = await update(at);
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /^@lf\/airtable: 0\.14\.0 to 0\.14\.1$/m);
  assert.ok(run.out.includes('(UPDATE_NEW_HOSTS)'), run.out);
  assert.equal(lockedVersion(at.dir), '0.14.1');
  assert.equal(lockedVersion(at.dir, '@lf/other'), '0.3.0');
  assert.deepEqual(readFileSync(join(at.dir, 'lf-modules/@lf/airtable/module.wasm')), wasmOf('@lf/airtable 0.14.1'));
  assert.deepEqual(readFileSync(join(at.dir, 'lf-modules/@lf/other/module.wasm')), wasmOf('@lf/other 0.3.0'));
});

test('remove takes a module out of lf-modules and lf.lock', async () => {
  const fake = await registry();
  const at = await added(fake);
  const run = await remove(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^removed @lf\/airtable 0\.14\.0 from lf-modules\/ and lf\.lock$/m);
  assert.equal(existsSync(join(at.dir, 'lf-modules/@lf/airtable')), false);
  assert.deepEqual(lockOf(at.dir).modules, {});
});

test('remove of a module not in lf.lock is refused', async () => {
  const fake = await registry();
  const at = await added(fake);
  const run = await remove(at, '@acme/crm');
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('@acme/crm is not in lf.lock. (MODULE_NOT_IN_LOCK)'), run.out);
  assert.ok(existsSync(join(at.dir, 'lf-modules/@lf/airtable/lf-module.json')));
});

test('remove of a module whose folder is a link is refused, and the link target is left alone', async () => {
  const fake = await registry();
  const at = await added(fake);
  const outside = mkdtempSync(join(tmpdir(), 'lf-registry-outside-'));
  writeFileSync(join(outside, 'keep.txt'), 'mine');
  const folder = join(at.dir, 'lf-modules/@lf/airtable');
  rmSync(folder, { recursive: true });
  symlinkSync(outside, folder);
  const before = lockText(at.dir);
  const run = await remove(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('lf-modules/@lf/airtable is a link.'), run.out);
  assert.ok(run.out.includes('(MODULE_FOLDER_LINKED)'), run.out);
  assert.deepEqual(readdirSync(outside), ['keep.txt']);
  assert.equal(readFileSync(join(outside, 'keep.txt'), 'utf8'), 'mine');
  assert.equal(lockText(at.dir), before);
});

test('remove hands a settings file back to the bundled module', async () => {
  const fake = await registry();
  const at = await added(fake);
  const settings = join(at.dir, 'externals/airtable/lf-external.yaml');
  mkdirSync(dirname(settings), { recursive: true });
  writeFileSync(settings, 'name: airtable\ncomponent: "@lf/airtable"\n');
  const run = await remove(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^removed @lf\/airtable 0\.14\.0 from lf-modules\/ and lf\.lock$/m);
  assert.match(run.out, /^externals\/airtable still names @lf\/airtable, so it runs the version bundled with this listen-fire$/m);
  const modules = process.env.LF_MODULES_DIR;
  const built = modules === undefined ? undefined : join(modules, 'airtable/dist/airtable.wasm');
  assert.ok(built !== undefined && existsSync(built), `${built ?? 'LF_MODULES_DIR'} is not built: build it: corepack pnpm --filter @listen-fire/airtable build:component`);
  assert.equal(lfNow(at.dir, 'check').code, 0);
});

test('remove of a module a settings file names, with nothing bundled, says to add it again', async () => {
  const fake = await registry();
  fake.push('listen-fire/modules/nonesuch', '0.1.0', component('0.1.0', {}, '@lf/nonesuch'));
  const at = project(fake);
  await add(at, '@lf/nonesuch');
  const settings = join(at.dir, 'externals/nonesuch/lf-external.yaml');
  mkdirSync(dirname(settings), { recursive: true });
  writeFileSync(settings, 'name: nonesuch\ncomponent: "@lf/nonesuch"\n');
  const run = await remove(at, '@lf/nonesuch');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^externals\/nonesuch still names @lf\/nonesuch, and this listen-fire bundles no such module: add it again, or delete externals\/nonesuch$/m);
});

test('update --json and remove --json are refused by name', async () => {
  const fake = await registry();
  const at = await added(fake);
  const updated = await update(at, '--json');
  assert.notEqual(updated.code, 0, updated.out);
  assert.ok(updated.out.includes('listen-fire update has no --json form yet. Leave out --json; an agent reads lf.lock.'), updated.out);
  const removed = await remove(at, '@lf/airtable', '--json');
  assert.notEqual(removed.code, 0, removed.out);
  assert.ok(removed.out.includes('listen-fire remove has no --json form yet. Leave out --json; an agent reads lf.lock.'), removed.out);
  assert.ok(existsSync(join(at.dir, 'lf-modules/@lf/airtable')));
});

test('update refuses an lf.lock that is a link, and writes nothing through it', async () => {
  const fake = await registry();
  const at = await added(fake);
  fake.push(REPOSITORY, '0.14.2', component('0.14.2'));
  const elsewhere = join(mkdtempSync(join(tmpdir(), 'lf-registry-outside-')), 'lf.lock');
  renameSync(join(at.dir, 'lf.lock'), elsewhere);
  symlinkSync(elsewhere, join(at.dir, 'lf.lock'));
  const before = readFileSync(elsewhere, 'utf8');
  const run = await update(at);
  assert.notEqual(run.code, 0, run.out);
  assert.ok(run.out.includes('it is a link, and listen-fire reads lf.lock only as a real file'), run.out);
  assert.ok(run.out.includes('(LOCK_UNREADABLE)'), run.out);
  assert.equal(readFileSync(elsewhere, 'utf8'), before);
  assert.equal(readFileSync(join(at.dir, 'lf-modules/@lf/airtable/lf-module.json'), 'utf8').includes('0.14.0'), true);
});

// A module that keeps state: module-kit's keeper component, added from the registry and run through a credential.
const KEEPER_BUILD = join(REPO, 'packages/module-kit/__test__/fixtures/keeper/build.mjs');

const RUNS_KEEPER = `import { \`@lf/keeper\` as keeper } from adapters
import { k1 } from credentials

far = connect keeper using k1

function look(run: <manual-[:Invocations]->>) {
  l1 = far-[r2:Notes]-> {
    return r2
  }
  return count(l1)
}

listen to manual-[:Invocations]-> fire look
`;

function keeper(version: string): PushedEntry {
  const wasm = readFileSync(execFileSync(process.execPath, [KEEPER_BUILD], { encoding: 'utf8' }).trim());
  return { manifest: { name: '@lf/keeper', version, protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], capabilities: ['state'] }, wasm };
}

// A version of the keeper that no longer declares state: another component, since a manifest must declare what its component imports.
const HASHER_BUILD = join(REPO, 'packages/module-kit/__test__/fixtures/hasher/build.mjs');

function keeperWithoutState(version: string): PushedEntry {
  const built: { path: string } = JSON.parse(execFileSync(process.execPath, [HASHER_BUILD], { encoding: 'utf8' }).trim());
  return { manifest: { name: '@lf/keeper', version, protocol: 2, protocolMinor: 0, runs: 'component', reaches: [] }, wasm: readFileSync(built.path) };
}

/** A project that added the keeper module and ran it once, so one credential holds a state. */
async function keeping(fake: FakeRegistry): Promise<Project> {
  fake.push('listen-fire/modules/keeper', '0.1.0', keeper('0.1.0'));
  const at = project(fake);
  list.follow('@lf/keeper', fake, []);
  await add(at, '@lf/keeper');
  mkdirSync(join(at.dir, '.lf'), { recursive: true });
  writeFileSync(join(at.dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const credential = await lf(at.dir, ['credential', 'add', '--module', 'keeper', 'k1'], { answers: ['secret-token'], env: at.env }).done;
  assert.equal(credential.code, 0, credential.out);
  writeFileSync(join(at.dir, 'movements/main.mvt'), RUNS_KEEPER);
  runKeeper(at);
  return at;
}

function runKeeper(at: Project): void {
  const ran = spawnSync(...lfCommand(['run', 'look']), { cwd: at.dir, env: { ...process.env, ...at.env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  assert.equal(ran.status, 0, `${ran.stdout}${ran.stderr}`);
}

function states(at: Project): string {
  const listed = spawnSync(...lfCommand(['modules', 'state', 'list']), { cwd: at.dir, env: { ...process.env, ...at.env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  assert.equal(listed.status, 0, `${listed.stdout}${listed.stderr}`);
  return listed.stdout.trim();
}

/** Makes the project's state file unopenable: a folder where the SQLite file would be. */
function breakStore(at: Project): void {
  rmSync(join(at.dir, '.lf/state.db'), { force: true });
  rmSync(join(at.dir, '.lf/state.db-wal'), { force: true });
  rmSync(join(at.dir, '.lf/state.db-shm'), { force: true });
  mkdirSync(join(at.dir, '.lf/state.db'));
}

test('remove deletes the state a module kept, and the module added again starts empty', async () => {
  const fake = await registry();
  const at = await keeping(fake);
  assert.match(states(at), /@lf\/keeper {2}k1 {2}1 keys/);
  const run = await remove(at, '@lf/keeper');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^deleted 1 state kept by @lf\/keeper \(1 key\)$/m);
  assert.match(run.out, /^removed @lf\/keeper 0\.1\.0 from lf-modules\/ and lf\.lock$/m);
  assert.match(states(at), /no module state is kept here/);
  await add(at, '@lf/keeper');
  runKeeper(at);
  assert.match(states(at), /@lf\/keeper {2}k1 {2}1 keys/);
  const entries = spawnSync(...lfCommand(['modules', 'state', 'list', 'k1']), { cwd: at.dir, env: { ...process.env, ...at.env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  assert.match(entries.stdout.trim(), /^@lf\/keeper {2}reads {2}1$/, 'a state that began empty counts one read, not two');
});

test('update leaves the state a module kept', async () => {
  const fake = await registry();
  const at = await keeping(fake);
  fake.push('listen-fire/modules/keeper', '0.1.1', keeper('0.1.1'));
  const run = await update(at);
  assert.equal(run.code, 0, run.out);
  assert.equal(lockedVersion(at.dir, '@lf/keeper'), '0.1.1');
  assert.match(states(at), /@lf\/keeper {2}k1 {2}1 keys/);
});

test('a component replaced by a Node module that is then refused keeps its folder, its state and its lock entry', async () => {
  const fake = await registry();
  const at = await keeping(fake);
  const entry = await (await fetch(`${list.base}/@lf/keeper.json`)).json();
  const integrity = `sha512-${createHash('sha512').update('a file').digest('base64')}`;
  const facts = { integrity, engines: '>=24', packages: 1, installedBytes: 1024, installScripts: [], source: 'https://github.com/acme/keeper', revision: 'abc1234' };
  list.put('@lf/keeper', { ...entry, node: { package: '@lf-test/keeper', start: 'lf-external.yaml', versions: { '0.2.0': facts } } });
  const lock = readFileSync(join(at.dir, 'lf.lock'), 'utf8');
  const wasm = readFileSync(join(at.dir, 'lf-modules/@lf/keeper/module.wasm'));
  // No consent; then consent and no npm.
  for (const [args, code] of [[['add', '@lf/keeper@0.2.0'], 'NODE_MODULE_NOT_CONSENTED'], [['add', '@lf/keeper@0.2.0', '--yes'], 'NODE_MODULE_NPM_MISSING']] as const) {
    const refused = await lf(at.dir, [...args], { answers: [], env: { ...at.env, LF_NPM: join(at.dir, 'no-such-npm') } }).done;
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, new RegExp(`\\(${code}\\)`));
    assert.doesNotMatch(refused.out, /deleted/);
    assert.equal(readFileSync(join(at.dir, 'lf.lock'), 'utf8'), lock);
    assert.deepEqual(readFileSync(join(at.dir, 'lf-modules/@lf/keeper/module.wasm')), wasm);
    assert.match(states(at), /@lf\/keeper {2}k1 {2}1 keys/);
  }
});

test('a component that keeps state, added where a Node module is pinned, finds none of the state kept under its name', async () => {
  const fake = await registry();
  const at = await keeping(fake);
  // As a crash between the lock write and the state's deletion leaves it: lf.lock pins a Node module under the
  // name, and the state the component kept is still there.
  const integrity = `sha512-${createHash('sha512').update('a file').digest('base64')}`;
  const node = { listed: true, node: { engines: '>=24', integrity, package: '@lf-test/keeper', start: 'lf-external.yaml' }, range: '0', version: '0.2.0' };
  writeFileSync(join(at.dir, 'lf.lock'), `${JSON.stringify({ lockVersion: 2, modules: { '@lf/keeper': node } }, null, 2)}\n`);
  const run = await lf(at.dir, ['add', '@lf/keeper@0.1.0', '--yes'], { env: at.env }).done;
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^deleted 1 state kept by @lf\/keeper \(1 key\)$/m);
  assert.match(states(at), /no module state is kept here/);
});

test('update to a version that no longer declares state deletes the state first and says so', async () => {
  const fake = await registry();
  const at = await keeping(fake);
  fake.push('listen-fire/modules/keeper', '0.1.1', keeperWithoutState('0.1.1'));
  const run = await update(at);
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^deleted 1 state kept by @lf\/keeper \(1 key\)$/m);
  assert.match(run.out, /^@lf\/keeper: 0\.1\.0 to 0\.1\.1$/m);
  assert.equal(lockedVersion(at.dir, '@lf/keeper'), '0.1.1');
  assert.match(states(at), /no module state is kept here/);
});

test('update to a version that no longer declares state, with the store unopenable, moves nothing', async () => {
  const fake = await registry();
  const at = await keeping(fake);
  fake.push('listen-fire/modules/keeper', '0.1.1', keeperWithoutState('0.1.1'));
  breakStore(at);
  const lockBefore = lockText(at.dir);
  const run = await update(at);
  assert.notEqual(run.code, 0, run.out);
  assert.match(run.out, /@lf\/keeper's module state could not be deleted \(.+\)\. Nothing was changed\./);
  assert.equal(lockText(at.dir), lockBefore);
});

test('add of a version that no longer declares state, over the pinned one, deletes the state first and says so', async () => {
  const fake = await registry();
  const at = await keeping(fake);
  fake.push('listen-fire/modules/keeper', '0.1.1', keeperWithoutState('0.1.1'));
  const run = await lf(at.dir, ['add', '@lf/keeper@0.1.1', '--yes'], { env: at.env }).done;
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^deleted 1 state kept by @lf\/keeper \(1 key\)$/m);
  assert.equal(lockedVersion(at.dir, '@lf/keeper'), '0.1.1');
  assert.match(states(at), /no module state is kept here/);
});

test('update between two versions that declare state leaves the state and says nothing of it', async () => {
  const fake = await registry();
  const at = await keeping(fake);
  fake.push('listen-fire/modules/keeper', '0.1.1', keeper('0.1.1'));
  const run = await update(at);
  assert.equal(run.code, 0, run.out);
  assert.doesNotMatch(run.out, /deleted/);
  assert.match(states(at), /@lf\/keeper {2}k1 {2}1 keys/);
});

test('remove of a module that declares no state never opens the store', async () => {
  const fake = await registry();
  const at = await keeping(fake);
  fake.push(REPOSITORY, '0.14.0', component('0.14.0'));
  await add(at, '@lf/airtable');
  breakStore(at);
  const run = await remove(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.doesNotMatch(run.out, /module state/);
  assert.equal(existsSync(join(at.dir, 'lf-modules/@lf/airtable')), false);
});

test('remove of a module that keeps state, with the store unopenable, removes nothing', async () => {
  const fake = await registry();
  const at = await keeping(fake);
  breakStore(at);
  const lockBefore = lockText(at.dir);
  const wasmBefore = readFileSync(join(at.dir, 'lf-modules/@lf/keeper/module.wasm'));
  const run = await remove(at, '@lf/keeper');
  assert.notEqual(run.code, 0, run.out);
  assert.match(run.out, /@lf\/keeper's module state could not be deleted \(.+\)\. Nothing was removed\./);
  assert.equal(lockText(at.dir), lockBefore);
  assert.deepEqual(readFileSync(join(at.dir, 'lf-modules/@lf/keeper/module.wasm')), wasmBefore);
});

test('remove of a module that keeps state, before it ever ran, says nothing of state', async () => {
  const fake = await registry();
  fake.push('listen-fire/modules/keeper', '0.1.0', keeper('0.1.0'));
  const at = project(fake);
  list.follow('@lf/keeper', fake, []);
  await add(at, '@lf/keeper');
  const run = await remove(at, '@lf/keeper');
  assert.equal(run.code, 0, run.out);
  assert.doesNotMatch(run.out, /deleted/);
  assert.equal(existsSync(join(at.dir, '.lf/state.db')), false, 'no state file is made to delete from');
});
