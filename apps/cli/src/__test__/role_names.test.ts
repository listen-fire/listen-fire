// A module that fills a role, written `role=@scope/name`, through `add`, `install`,
// `update` and `remove`: the real binary against a container registry and a modules
// list in memory. The `.wasm` is a few bytes, not a component: a limiter module is
// loaded only by connect, modules show and a run (role_module.test.ts), and each refuses this one.
// What a command says of a role this release does not run is shown with an OCR module.

import assert from 'node:assert/strict';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, before, test } from 'node:test';

import { lf as lfNow } from './example';
import { repositoryOf, startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { startFakeRegistry, type FakeRegistry } from './fake_registry';
import { lf } from './interactive';

const ROLE = 'limiter=@lf/postgres';
const PLAIN = '@lf/postgres';
/** A role this release does not run. */
/** A module of a role this release does not run. */
const UNRUN = 'wake=@lf/postgres';
const WASM = Buffer.from('\0asm a module that fills a role');

function manifest(version: string, fields: Record<string, unknown> = {}): Record<string, unknown> {
  return { name: PLAIN, version, protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], ...fields };
}

const roleModule = (version: string) => ({ manifest: manifest(version, { role: 'limiter' }), wasm: WASM });
const adapter = (version: string) => ({ manifest: manifest(version), wasm: WASM });

const opened: FakeRegistry[] = [];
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

interface Setup {
  dir: string;
  env: Record<string, string>;
  fake: FakeRegistry;
}

function setup(fake: FakeRegistry): Setup {
  const parent = mkdtempSync(join(tmpdir(), 'lf-role-names-'));
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  for (const name of [ROLE, PLAIN, UNRUN, '@acme/limiter_postgres']) list.follow(name, fake, []);
  return { dir: join(parent, 'proj'), fake, env: { LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(parent, 'cache') } };
}

function run(at: Setup, ...args: string[]): Promise<{ code: number; out: string }> {
  return lf(at.dir, args, { env: at.env }).done;
}

function lockOf(dir: string): { lockVersion: number; modules: Record<string, Record<string, unknown>> } {
  return JSON.parse(readFileSync(join(dir, 'lf.lock'), 'utf8'));
}

function nothingAdded(dir: string): void {
  assert.equal(existsSync(join(dir, 'lf-modules')), false, 'no lf-modules/');
  assert.equal(existsSync(join(dir, 'lf.lock')), false, 'no lf.lock');
}

/** A project holding the role module at 1.2.0 and the adapter of the same name at 1.0.0, added by name. */
async function both(): Promise<Setup> {
  const fake = await registry();
  fake.push(repositoryOf(ROLE), '1.2.0', roleModule('1.2.0'));
  fake.push(repositoryOf(PLAIN), '1.0.0', adapter('1.0.0'));
  const at = setup(fake);
  assert.equal((await run(at, 'add', ROLE, '--yes')).code, 0);
  assert.equal((await run(at, 'add', PLAIN, '--yes')).code, 0);
  return at;
}

/** A project holding the OCR module at 1.0.0, added by name. */
async function unrun(): Promise<Setup> {
  const fake = await registry();
  fake.push(repositoryOf(UNRUN), '1.0.0', { manifest: manifest('1.0.0', { role: 'wake' }), wasm: WASM });
  const at = setup(fake);
  assert.equal((await run(at, 'add', UNRUN, '--yes')).code, 0);
  return at;
}

/** A checkout of `from`: what version control holds, with no lf-modules/. */
function checkout(from: Setup): Setup {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-role-names-checkout-')), 'proj');
  mkdirSync(dir, { recursive: true });
  for (const name of ['lf.yaml', 'lf.lock', 'movements']) cpSync(join(from.dir, name), join(dir, name), { recursive: true });
  return { ...from, dir };
}

test('add of a written role form takes the version after it, pins the form, and says to connect it next', async () => {
  const fake = await registry();
  fake.push(repositoryOf(ROLE), '1.2.0', roleModule('1.2.0'));
  fake.push(repositoryOf(ROLE), '1.3.0', roleModule('1.3.0'));
  const at = setup(fake);
  const added = await run(at, 'add', `${ROLE}@1.2`, '--yes');
  assert.equal(added.code, 0, added.out);
  assert.match(added.out, /^limiter=@lf\/postgres 1\.2\.0, from /m);
  assert.match(added.out, /^It fills the limiter role\.$/m);
  const lines = added.out.trim().split('\n');
  assert.equal(lines.at(-1), 'next: listen-fire connect limiter=@lf/postgres');
  assert.ok(!added.out.includes('does not work with') && !added.out.includes('MODULE_ROLE_NOT_SUPPORTED'), added.out);
  const lock = lockOf(at.dir);
  assert.equal(lock.lockVersion, 2);
  assert.deepEqual(Object.keys(lock.modules), [ROLE]);
  assert.equal(lock.modules[ROLE]?.version, '1.2.0');
  assert.equal(lock.modules[ROLE]?.range, '1.2');
  assert.equal(existsSync(join(at.dir, 'lf-modules/limiter=@lf/postgres/lf-module.json')), true);
  const again = await run(at, 'install', '--frozen');
  assert.equal(again.code, 0, again.out);
  assert.match(again.out, /^limiter=@lf\/postgres 1\.2\.0: already installed$/m);
});

test('add of a role module prints the .gitignore note before the line saying to connect it next', async () => {
  const fake = await registry();
  fake.push(repositoryOf(ROLE), '1.2.0', roleModule('1.2.0'));
  const at = setup(fake);
  const target = join(mkdtempSync(join(tmpdir(), 'lf-role-names-outside-')), 'ignore');
  writeFileSync(target, 'the person\'s own file');
  rmSync(join(at.dir, '.gitignore'), { force: true });
  symlinkSync(target, join(at.dir, '.gitignore'));
  const added = await run(at, 'add', ROLE, '--yes');
  assert.equal(added.code, 0, added.out);
  const lines = added.out.trim().split('\n');
  assert.match(added.out, /^\.gitignore was not changed \(it is a link\)\./m);
  assert.equal(lines.at(-1), 'next: listen-fire connect limiter=@lf/postgres');
});

test('add of a module whose role this release does not run says so last, and not to connect it', async () => {
  const fake = await registry();
  fake.push(repositoryOf(UNRUN), '1.0.0', { manifest: manifest('1.0.0', { role: 'wake' }), wasm: WASM });
  const at = setup(fake);
  const added = await run(at, 'add', UNRUN, '--yes');
  assert.equal(added.code, 0, added.out);
  assert.equal(added.out.trim().split('\n').at(-1), 'wake=@lf/postgres fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles.');
  assert.ok(!added.out.includes('next: listen-fire connect'), added.out);
});

test('the adapter of the same name sits in one project beside the role module', async () => {
  const at = await both();
  assert.deepEqual(Object.keys(lockOf(at.dir).modules).sort(), [PLAIN, ROLE]);
  assert.equal(existsSync(join(at.dir, 'lf-modules/@lf/postgres/lf-module.json')), true);
  assert.equal(existsSync(join(at.dir, 'lf-modules/limiter=@lf/postgres/lf-module.json')), true);
  assert.equal((await run(at, 'check')).code, 0);
});

test('a module whose connection name is the role module\'s is refused', async () => {
  const at = await both();
  at.fake.push(repositoryOf('@acme/limiter_postgres'), '1.0.0', { manifest: manifest('1.0.0', { name: '@acme/limiter_postgres' }), wasm: WASM });
  const refused = await run(at, 'add', '@acme/limiter_postgres', '--yes');
  assert.notEqual(refused.code, 0);
  assert.match(refused.out, /"limiter_postgres"/);
  assert.match(refused.out, /MODULE_NAME_TAKEN/);
  assert.deepEqual(Object.keys(lockOf(at.dir).modules).sort(), [PLAIN, ROLE]);
});

test('a list entry and a registry manifest must both say the role asked for', async () => {
  const fake = await registry();
  const at = setup(fake);
  list.put(ROLE, { name: PLAIN, address: `${fake.address}/${repositoryOf(ROLE)}`, hosts: [], versions: {} });
  const noRoleInList = await run(at, 'add', ROLE, '--yes');
  assert.notEqual(noRoleInList.code, 0);
  assert.match(noRoleInList.out, /MODULES_LIST_ENTRY_INVALID/);
  assert.match(noRoleInList.out, /its "name" and "role" are @lf\/postgres, not limiter=@lf\/postgres/);
  nothingAdded(at.dir);
  list.follow(ROLE, fake, []);
  fake.push(repositoryOf(ROLE), '1.0.0', adapter('1.0.0'));
  const noRoleInRegistry = await run(at, 'add', ROLE, '--yes');
  assert.notEqual(noRoleInRegistry.code, 0);
  assert.match(noRoleInRegistry.out, /MODULE_NAME_MISMATCH/);
  assert.match(noRoleInRegistry.out, /holds @lf\/postgres, not limiter=@lf\/postgres\./);
  nothingAdded(at.dir);
});

test('nothing under @builtin/ is added, by name or by address', async () => {
  const fake = await registry();
  const at = setup(fake);
  fake.push('acme/builtin-x', '1.0.0', { manifest: manifest('1.0.0', { name: '@builtin/x' }), wasm: WASM });
  const byAddress = await run(at, 'add', `${fake.address}/acme/builtin-x`, '--yes');
  assert.notEqual(byAddress.code, 0);
  assert.match(byAddress.out, /MODULE_NAME_RESERVED/);
  nothingAdded(at.dir);
  for (const asked of ['limiter=@builtin/memory', '@builtin/memory']) {
    const refused = await run(at, 'add', asked, '--yes');
    assert.notEqual(refused.code, 0, asked);
    assert.match(refused.out, /MODULE_NAME_RESERVED/, asked);
    nothingAdded(at.dir);
  }
});

test('install brings both modules back, and a second install finds them there', async () => {
  const at = await both();
  const clean = checkout(at);
  const first = await run(clean, 'install');
  assert.equal(first.code, 0, first.out);
  assert.match(first.out, /^limiter=@lf\/postgres 1\.2\.0: installed$/m);
  assert.match(first.out, /^@lf\/postgres 1\.0\.0: installed$/m);
  assert.equal(existsSync(join(clean.dir, 'lf-modules/limiter=@lf/postgres/module.wasm')), true);
  assert.equal(existsSync(join(clean.dir, 'lf-modules/@lf/postgres/module.wasm')), true);
  const second = await run(clean, 'install');
  assert.equal(second.code, 0, second.out);
  assert.match(second.out, /^limiter=@lf\/postgres 1\.2\.0: already installed$/m);
  assert.match(second.out, /^@lf\/postgres 1\.0\.0: already installed$/m);
});

test('update of a written role form moves it when the list holds a newer version', async () => {
  const fake = await registry();
  fake.push(repositoryOf(ROLE), '1.2.0', roleModule('1.2.0'));
  const at = setup(fake);
  assert.equal((await run(at, 'add', ROLE, '--yes')).code, 0);
  fake.push(repositoryOf(ROLE), '1.3.0', roleModule('1.3.0'));
  const updated = await run(at, 'update', ROLE);
  assert.equal(updated.code, 0, updated.out);
  assert.match(updated.out, /^limiter=@lf\/postgres: 1\.2\.0 to 1\.3\.0$/m);
  assert.equal(lockOf(at.dir).modules[ROLE]?.version, '1.3.0');
  const held = JSON.parse(readFileSync(join(at.dir, 'lf-modules/limiter=@lf/postgres/lf-module.json'), 'utf8'));
  assert.equal(held.version, '1.3.0');
  const plain = await run(at, 'update', PLAIN);
  assert.notEqual(plain.code, 0);
  assert.match(plain.out, /@lf\/postgres is not in lf\.lock \(limiter=@lf\/postgres is\)\./);
});

test('remove takes a written form: the plain name leaves the role module, and the role form leaves the adapter', async () => {
  const at = await both();
  const bare = await run(at, 'remove', 'postgres');
  assert.notEqual(bare.code, 0);
  assert.match(bare.out, /postgres is not in lf\.lock\./);
  const adapterOut = await run(at, 'remove', PLAIN);
  assert.equal(adapterOut.code, 0, adapterOut.out);
  assert.deepEqual(Object.keys(lockOf(at.dir).modules), [ROLE]);
  assert.equal(existsSync(join(at.dir, 'lf-modules/@lf')), false);
  assert.equal(existsSync(join(at.dir, 'lf-modules/limiter=@lf/postgres/lf-module.json')), true);
  const only = await run(at, 'remove', PLAIN);
  assert.notEqual(only.code, 0);
  assert.match(only.out, /@lf\/postgres is not in lf\.lock \(limiter=@lf\/postgres is\)\./);
  assert.match(only.out, /MODULE_NOT_IN_LOCK/);
  const roleOut = await run(at, 'remove', ROLE);
  assert.equal(roleOut.code, 0, roleOut.out);
  assert.deepEqual(Object.keys(lockOf(at.dir).modules), []);
  assert.equal(existsSync(join(at.dir, 'lf-modules/limiter=@lf')), false);
});

test('check passes in a project whose lock holds only a role module that nothing names', async () => {
  const fake = await registry();
  fake.push(repositoryOf(ROLE), '1.2.0', roleModule('1.2.0'));
  const at = setup(fake);
  assert.equal((await run(at, 'add', ROLE, '--yes')).code, 0);
  const checked = await run(at, 'check');
  assert.equal(checked.code, 0, checked.out);
});

test('install --frozen accepts a format 1 lock and leaves it byte for byte; install writes format 2', async () => {
  const fake = await registry();
  fake.push(repositoryOf(PLAIN), '1.0.0', adapter('1.0.0'));
  const at = setup(fake);
  assert.equal((await run(at, 'add', PLAIN, '--yes')).code, 0);
  const text = readFileSync(join(at.dir, 'lf.lock'), 'utf8');
  assert.match(text, /"lockVersion": 2/);
  const format1 = text.replace('"lockVersion": 2', '"lockVersion": 1');
  const clean = checkout(at);
  writeFileSync(join(clean.dir, 'lf.lock'), format1);
  const frozen = await run(clean, 'install', '--frozen');
  assert.equal(frozen.code, 0, frozen.out);
  assert.match(frozen.out, /^@lf\/postgres 1\.0\.0: installed$/m);
  assert.equal(readFileSync(join(clean.dir, 'lf.lock'), 'utf8'), format1);
  const plain = await run(clean, 'install');
  assert.equal(plain.code, 0, plain.out);
  assert.equal(readFileSync(join(clean.dir, 'lf.lock'), 'utf8'), text);
  assert.equal(lockOf(clean.dir).lockVersion, 2);
});

test('install --frozen still refuses a format 1 lock that differs in anything but its number', async () => {
  const fake = await registry();
  fake.push(repositoryOf(PLAIN), '1.0.0', adapter('1.0.0'));
  const at = setup(fake);
  assert.equal((await run(at, 'add', PLAIN, '--yes')).code, 0);
  const clean = checkout(at);
  const wide = JSON.stringify(JSON.parse(readFileSync(join(clean.dir, 'lf.lock'), 'utf8').replace('"lockVersion": 2', '"lockVersion": 1')), null, 4);
  writeFileSync(join(clean.dir, 'lf.lock'), `${wide}\n`);
  const frozen = await run(clean, 'install', '--frozen');
  assert.notEqual(frozen.code, 0);
  assert.match(frozen.out, /LOCK_WOULD_CHANGE/);
  assert.equal(readFileSync(join(clean.dir, 'lf.lock'), 'utf8'), `${wide}\n`);
  assert.equal(existsSync(join(clean.dir, 'lf-modules')), false);
});

test('update of one written form leaves the module of the same name in the other form as it was', async () => {
  const at = await both();
  at.fake.push(repositoryOf(ROLE), '1.3.0', roleModule('1.3.0'));
  at.fake.push(repositoryOf(PLAIN), '1.1.0', adapter('1.1.0'));
  const adapterBefore = readFileSync(join(at.dir, 'lf-modules/@lf/postgres/lf-module.json'), 'utf8');
  const lockBefore = lockOf(at.dir).modules[PLAIN];
  const updated = await run(at, 'update', ROLE);
  assert.equal(updated.code, 0, updated.out);
  assert.equal(lockOf(at.dir).modules[ROLE]?.version, '1.3.0');
  assert.deepEqual(lockOf(at.dir).modules[PLAIN], lockBefore);
  assert.equal(readFileSync(join(at.dir, 'lf-modules/@lf/postgres/lf-module.json'), 'utf8'), adapterBefore);
  const roleAfter = readFileSync(join(at.dir, 'lf-modules/limiter=@lf/postgres/lf-module.json'), 'utf8');
  const lockRole = lockOf(at.dir).modules[ROLE];
  const plain = await run(at, 'update', PLAIN);
  assert.equal(plain.code, 0, plain.out);
  assert.equal(lockOf(at.dir).modules[PLAIN]?.version, '1.1.0');
  assert.deepEqual(lockOf(at.dir).modules[ROLE], lockRole);
  assert.equal(readFileSync(join(at.dir, 'lf-modules/limiter=@lf/postgres/lf-module.json'), 'utf8'), roleAfter);
});

test('remove of one written form leaves the module of the same name in the other form as it was', async () => {
  const at = await both();
  const roleFolder = readFileSync(join(at.dir, 'lf-modules/limiter=@lf/postgres/lf-module.json'), 'utf8');
  const roleLock = lockOf(at.dir).modules[ROLE];
  const removed = await run(at, 'remove', PLAIN);
  assert.equal(removed.code, 0, removed.out);
  assert.deepEqual(Object.keys(lockOf(at.dir).modules), [ROLE]);
  assert.deepEqual(lockOf(at.dir).modules[ROLE], roleLock);
  assert.equal(readFileSync(join(at.dir, 'lf-modules/limiter=@lf/postgres/lf-module.json'), 'utf8'), roleFolder);
  const second = await both();
  const adapterFolder = readFileSync(join(second.dir, 'lf-modules/@lf/postgres/lf-module.json'), 'utf8');
  const adapterLock = lockOf(second.dir).modules[PLAIN];
  const roleRemoved = await run(second, 'remove', ROLE);
  assert.equal(roleRemoved.code, 0, roleRemoved.out);
  assert.deepEqual(Object.keys(lockOf(second.dir).modules), [PLAIN]);
  assert.deepEqual(lockOf(second.dir).modules[PLAIN], adapterLock);
  assert.equal(readFileSync(join(second.dir, 'lf-modules/@lf/postgres/lf-module.json'), 'utf8'), adapterFolder);
  assert.equal(existsSync(join(second.dir, 'lf-modules/limiter=@lf')), false);
});

const HELLO = join(resolve(__dirname, '../../../..'), 'crates/module-component/tests/fixture/hello/hello.wasm');

/** A module's folder as `modules publish` reads it, holding `file` as its component. */
function folderOf(options: { lf: Record<string, unknown>; file: Buffer }): string {
  const folder = mkdtempSync(join(tmpdir(), 'lf-role-names-folder-'));
  mkdirSync(join(folder, 'dist'));
  writeFileSync(join(folder, 'package.json'), JSON.stringify({ name: 'postgres', version: '1.2.0', lf: { component: 'dist/m.wasm', ...options.lf } }));
  writeFileSync(join(folder, 'dist/m.wasm'), options.file);
  return folder;
}

async function publishing(folder: string, fake: FakeRegistry): Promise<{ code: number; out: string }> {
  const port = fake.address.split(':')[1] ?? '';
  const env = { LF_CACHE_DIR: mkdtempSync(join(tmpdir(), 'lf-role-names-cache-')), [`LF_REGISTRY_TOKEN_127_0_0_1___${port}`]: 'publish-token-for-role-names' };
  return lf(folder, ['modules', 'publish', folder, '--to', `${fake.address}/acme/postgres`], { env }).done;
}

test('publish of a module that fills a role refuses a file that offers the adapter contract, and sends nothing', async () => {
  const fake = await registry();
  const folder = folderOf({ lf: { name: PLAIN, role: 'limiter' }, file: readFileSync(HELLO) });
  const refused = await publishing(folder, fake);
  assert.notEqual(refused.code, 0);
  assert.match(refused.out, /MODULE_CONTRACT_MISMATCH/);
  assert.match(refused.out, /limiter=@lf\/postgres says it fills the limiter role, but its file offers the adapter contract \(lf:module\/adapter@0\.1\.0\)\./);
  assert.deepEqual(fake.requests, []);
});

test('publish of a module whose role this release does not run says which roles it publishes, and sends nothing', async () => {
  const fake = await registry();
  const folder = folderOf({ lf: { name: PLAIN, role: 'wake' }, file: WASM });
  const refused = await publishing(folder, fake);
  assert.notEqual(refused.code, 0);
  assert.ok(refused.out.includes('wake=@lf/postgres fills the wake role. This release of listen-fire can publish an installed module that fills a role only in the limiter, models, judge, ocr and files roles. (MODULE_ROLE_NOT_SUPPORTED)'), refused.out);
  assert.deepEqual(fake.requests, []);
});

test('publish refuses a package whose lf.role is not a role, and one named under @builtin/', async () => {
  const fake = await registry();
  const vision = await publishing(folderOf({ lf: { name: PLAIN, role: 'vision' }, file: WASM }), fake);
  assert.notEqual(vision.code, 0);
  assert.match(vision.out, /lf\.role is "vision", which is not a role/);
  const reserved = await publishing(folderOf({ lf: { name: '@builtin/memory', role: 'limiter' }, file: WASM }), fake);
  assert.notEqual(reserved.code, 0);
  assert.match(reserved.out, /MODULE_NAME_RESERVED/);
  assert.deepEqual(fake.requests, []);
});

test('add of an entry that says it fills a role refuses a file that offers the adapter contract, and writes nothing', async () => {
  const fake = await registry();
  fake.push(repositoryOf(ROLE), '1.2.0', { manifest: manifest('1.2.0', { role: 'limiter' }), wasm: readFileSync(HELLO) });
  const at = setup(fake);
  const refused = await run(at, 'add', ROLE, '--yes');
  assert.notEqual(refused.code, 0);
  assert.match(refused.out, /MODULE_CONTRACT_MISMATCH/);
  assert.match(refused.out, /limiter=@lf\/postgres says it fills the limiter role, but its file offers the adapter contract/);
  nothingAdded(at.dir);
});

test('modules test of a folder that fills a role takes it, and asks for its kit facts as for any module', async () => {
  const folder = folderOf({ lf: { name: PLAIN, role: 'limiter' }, file: WASM });
  const refused = lfNow(folder, 'modules', 'test', folder);
  assert.notEqual(refused.code, 0);
  assert.match(refused.out, /@lf\/postgres declares no test kit facts \(lf\.kit in /);
  assert.ok(!refused.out.includes('MODULE_ROLE_NOT_SUPPORTED'), refused.out);
});

const NOT_RUN = 'wake=@lf/postgres fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles.';

test('connect of a locked limiter module loads its file, refusing one that does not compile, and of one that is not locked says how to add it, fetching nothing', async () => {
  const at = await both();
  const fetched = at.fake.requests.length;
  const externals = existsSync(join(at.dir, 'externals')) ? readdirSync(join(at.dir, 'externals')) : [];
  const locked = await run(at, 'connect', ROLE);
  assert.notEqual(locked.code, 0, locked.out);
  assert.match(locked.out, /^listen-fire: the limiter module limiter=@lf\/postgres: compiling the component/m);
  assert.ok(!existsSync(join(at.dir, '.lf/secrets.yaml')) || !readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8').includes('limiter_postgres'), 'no settings were written');

  const bare = setup(await registry());
  const absent = await run(bare, 'connect', ROLE);
  assert.notEqual(absent.code, 0, absent.out);
  assert.ok(absent.out.includes('limiter=@lf/postgres is not installed here: listen-fire add limiter=@lf/postgres'), absent.out);
  assert.equal(at.fake.requests.length, fetched, 'the locked project fetched nothing');
  assert.equal(bare.fake.requests.length, 0, 'the other project fetched nothing');
  nothingAdded(bare.dir);
  assert.deepEqual(existsSync(join(at.dir, 'externals')) ? readdirSync(join(at.dir, 'externals')) : [], externals, 'no settings file was written');
});

test('connect with no module lists the locked role module beside the adapter of its name, and the built in parts by their written form', async () => {
  const at = await both();
  const listed = await run(at, 'connect');
  assert.equal(listed.code, 0, listed.out);
  assert.match(listed.out, /^limiter=@lf\/postgres {2}installed limiter module; not set up \(listen-fire connect limiter=@lf\/postgres\)$/m);
  assert.match(listed.out, /^postgres {2}installed \(component @lf\/postgres 1\.0\.0/m);
  assert.match(listed.out, /^store=@builtin\/postgres {2}built-in store module; not set up \(listen-fire connect store=@builtin\/postgres\)$/m);
  const json = JSON.parse((await run(at, 'modules', '--json')).out).modules as Array<{ name: string; role?: string }>;
  assert.equal(json.find((m) => m.name === ROLE)?.role, 'limiter');
});

test('credential add of a role module says it takes no user credential, or that this release does not run its role', async () => {
  const at = await both();
  const added = await run(at, 'credential', 'add', '--module', ROLE, 'k1');
  assert.notEqual(added.code, 0, added.out);
  assert.ok(added.out.includes('limiter=@lf/postgres fills the limiter role and takes no user credential: listen-fire connect limiter=@lf/postgres sets it up'), added.out);
  const notRun = await run(await unrun(), 'credential', 'add', '--module', UNRUN, 'k1');
  assert.notEqual(notRun.code, 0, notRun.out);
  assert.ok(notRun.out.includes(NOT_RUN), notRun.out);
  const absent = await run(setup(await registry()), 'credential', 'add', '--module', ROLE, 'k1');
  assert.ok(absent.out.includes('limiter=@lf/postgres is not installed here: listen-fire add limiter=@lf/postgres'), absent.out);
});

test('modules show of a locked module whose role this release does not run prints what the lock holds and starts nothing', async () => {
  const at = await unrun();
  const json = await run(at, 'modules', 'show', UNRUN, '--json');
  assert.equal(json.code, 0, json.out);
  const shown = JSON.parse(json.out);
  assert.equal(shown.module, UNRUN);
  assert.equal(shown.role, 'wake');
  assert.equal(shown.version, '1.0.0');
  assert.equal(shown.runs, false);
  assert.deepEqual(shown.reaches, []);
  assert.ok(String(shown.source).includes(at.fake.address), json.out);

  const text = await run(at, 'modules', 'show', UNRUN);
  assert.equal(text.code, 0, text.out);
  assert.match(text.out, /^wake=@lf\/postgres \(wake role module\)$/m);
  assert.match(text.out, /^version 1\.0\.0, from /m);
  assert.ok(text.out.includes(NOT_RUN), text.out);
  assert.ok(!existsSync(join(at.dir, '.lf/externals')), 'no module was started, so no state folder was made');
});

test('modules show of a locked limiter starts it for its manifest, so a file that does not compile is said in place of its settings, the lock facts still shown', async () => {
  const at = await both();
  const text = await run(at, 'modules', 'show', ROLE);
  assert.equal(text.code, 0, text.out);
  assert.match(text.out, /^version 1\.2\.0, from /m);
  assert.match(text.out, /^settings: the module did not answer its manifest: the limiter module limiter=@lf\/postgres: compiling the component/m);
  const plain = await run(at, 'modules', 'show', PLAIN, '--json');
  assert.equal(JSON.parse(plain.out).role, undefined, 'the adapter of the same name is still its own');
});

test('lf.yaml writing a role in a core: value is refused, whichever role it writes', async () => {
  const at = await both();
  for (const value of ['store=@lf/postgres', 'limiter=@lf/postgres']) {
    const yaml = readFileSync(join(at.dir, 'lf.yaml'), 'utf8').replace(/\ncore:[\s\S]*$/, '');
    writeFileSync(join(at.dir, 'lf.yaml'), `${yaml}\ncore:\n  limiter: "${value}"\n`);
    const checked = await run(at, 'check');
    assert.notEqual(checked.code, 0, `${value}: ${checked.out}`);
    assert.ok(checked.out.includes('core.limiter: write "@lf/postgres": the key gives the role. (MODULE_NAME_INVALID)'), `${value}: ${checked.out}`);
    assert.ok(!checked.out.includes('MODULE_ROLE_NOT_SUPPORTED'), `${value}: ${checked.out}`);
  }
});

test("a project's own core module and an installed adapter of one entry name are refused when the project loads", async () => {
  const at = await both();
  mkdirSync(join(at.dir, 'externals/pgcore'), { recursive: true });
  writeFileSync(join(at.dir, 'externals/pgcore/lf-external.yaml'), 'name: postgres\nkind: core\nslot: limiter\ncommand: [node, l.js]\nsettings:\n  - { name: token, secret: true }\n');
  const checked = await run(at, 'check');
  assert.notEqual(checked.code, 0, checked.out);
  assert.ok(
    checked.out.includes('externals/pgcore would be connected as "postgres", a name @lf/postgres already has in this project. Remove one of them first. (MODULE_NAME_TAKEN)'),
    checked.out,
  );
});

test("a settings file adapter taking a role module's entry name is refused when the project loads", async () => {
  const at = await both();
  mkdirSync(join(at.dir, 'externals/lp'), { recursive: true });
  writeFileSync(join(at.dir, 'externals/lp/lf-external.yaml'), 'name: limiter_postgres\nurl: http://127.0.0.1:1/\n');
  const checked = await run(at, 'check');
  assert.notEqual(checked.code, 0, checked.out);
  assert.ok(
    checked.out.includes('externals/lp would be connected as "limiter_postgres", a name limiter=@lf/postgres already has in this project. Remove one of them first. (MODULE_NAME_TAKEN)'),
    checked.out,
  );
});

const BY_NAME = 'limiter=@lf/postgres is read as a module\'s name, since it holds =. No module that fills a role comes with this listen-fire. To test a module that fills a role, give its folder.';

test('a command that refuses a module that fills a role prints the refusal with its code; show keeps the bare note', async () => {
  const at = await both();
  const tested = await run(at, 'modules', 'test', ROLE);
  assert.notEqual(tested.code, 0, tested.out);
  assert.ok(tested.out.includes(BY_NAME), tested.out);
  assert.ok(!tested.out.includes('starts with @'), tested.out);
  const notRun = await unrun();
  const credential = await run(notRun, 'credential', 'add', '--module', UNRUN, 'k1');
  assert.ok(credential.out.includes(`${NOT_RUN} (MODULE_ROLE_NOT_SUPPORTED)`), credential.out);
  const shown = await run(notRun, 'modules', 'show', UNRUN);
  assert.equal(shown.code, 0, shown.out);
  assert.ok(shown.out.includes(NOT_RUN) && !shown.out.includes('MODULE_ROLE_NOT_SUPPORTED'), shown.out);
});

test('publish of a package whose lf.name holds a role says how a role is written, and sends nothing', async () => {
  const fake = await registry();
  const refused = await publishing(folderOf({ lf: { name: 'store=@lf/x' }, file: WASM }), fake);
  assert.notEqual(refused.code, 0);
  assert.ok(refused.out.includes('"store=@lf/x" is not a module name.'), refused.out);
  assert.ok(refused.out.includes('A module that fills a role is written role=@scope/name, with one of the roles models, judge, store, files, limiter, browser, wake, ocr, secrets, movements.'), refused.out);
  assert.deepEqual(fake.requests, []);
});

const ROLE_PROBE = join(resolve(__dirname, '../../../..'), 'crates/module-component/tests/fixture/role-probe/role-probe.wasm');

test('add refuses a role module whose manifest lies about its file, and writes nothing', async () => {
  const probe = readFileSync(ROLE_PROBE);
  const lies: Array<{ written: string; fields: Record<string, unknown>; code: string; says: string }> = [
    {
      written: ROLE,
      fields: { role: 'limiter', capabilities: [] },
      code: 'MODULE_CAPABILITIES_MISMATCH',
      says: 'module "limiter=@lf/postgres" declares capabilities [] in its package, but its component imports [connect]',
    },
    {
      written: 'models=@lf/postgres',
      fields: { role: 'models', capabilities: ['connect'] },
      code: 'MODULE_CONTRACT_MISMATCH',
      says: "models=@lf/postgres says it fills the models role, but its file offers the limiter role's contract (lf:module/limiter@0.1.0).",
    },
    {
      written: PLAIN,
      fields: { capabilities: [] },
      code: 'MODULE_CONTRACT_MISMATCH',
      says: "@lf/postgres says it is an adapter or a plugin, but its file offers the limiter role's contract (lf:module/limiter@0.1.0).",
    },
  ];
  for (const lie of lies) {
    const fake = await registry();
    fake.push(repositoryOf(lie.written), '1.0.0', { manifest: manifest('1.0.0', lie.fields), wasm: probe });
    const at = setup(fake);
    list.follow(lie.written, fake, []);
    const refused = await run(at, 'add', lie.written, '--yes');
    assert.notEqual(refused.code, 0, `${lie.written}: ${refused.out}`);
    assert.ok(refused.out.includes(lie.code), `${lie.written}: ${refused.out}`);
    assert.ok(refused.out.includes(lie.says), `${lie.written}: ${refused.out}`);
    nothingAdded(at.dir);
  }
});

test('check refuses a role module whose lock and manifest were edited by hand to say it fills no role', async () => {
  const fake = await registry();
  fake.push(repositoryOf(ROLE), '1.0.0', { manifest: manifest('1.0.0', { role: 'limiter', capabilities: ['connect'] }), wasm: readFileSync(ROLE_PROBE) });
  const at = setup(fake);
  const added = await run(at, 'add', ROLE, '--yes');
  assert.equal(added.code, 0, added.out);
  assert.equal((await run(at, 'check')).code, 0);

  const lock = lockOf(at.dir);
  const entry = lock.modules[ROLE] as Record<string, unknown> & { manifest: Record<string, unknown> };
  delete entry.manifest.role;
  lock.modules = { [PLAIN]: entry };
  writeFileSync(join(at.dir, 'lf.lock'), `${JSON.stringify(lock, null, 2)}\n`);
  mkdirSync(join(at.dir, 'lf-modules/@lf'), { recursive: true });
  cpSync(join(at.dir, 'lf-modules/limiter=@lf/postgres'), join(at.dir, 'lf-modules/@lf/postgres'), { recursive: true });
  rmSync(join(at.dir, 'lf-modules/limiter=@lf'), { recursive: true });
  const held = JSON.parse(readFileSync(join(at.dir, 'lf-modules/@lf/postgres/lf-module.json'), 'utf8'));
  delete held.role;
  writeFileSync(join(at.dir, 'lf-modules/@lf/postgres/lf-module.json'), JSON.stringify(held));

  const checked = await run(at, 'check');
  assert.equal(checked.code, 1, checked.out);
  assert.ok(checked.out.includes('MODULE_CONTRACT_MISMATCH'), checked.out);
  assert.ok(checked.out.includes("@lf/postgres says it is an adapter or a plugin, but its file offers the limiter role's contract (lf:module/limiter@0.1.0)."), checked.out);
});
