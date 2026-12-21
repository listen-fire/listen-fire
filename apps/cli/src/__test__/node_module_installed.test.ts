// An installed Node module started by the host to fill a role, end to end with the real binary: `add --yes` installs
// it from the list in memory and the npm registry stand in on loopback (node_module_world.ts), lf.yaml names it under
// `core:`, and `connect` or a run starts it. The package's start file is a small program that notes what it was given
// (its environment, arguments, open files and folder) and then runs this repository's fake role module. Every run
// has a scratch HOME and its install records in the test's own scratch folder. Without node 24 and npm, or openssl,
// a test skips by name.

import assert from 'node:assert/strict';
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { spawn } from 'node:child_process';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { startFakeRegistry } from './fake_registry';
import { lfBinary } from './lf_bin';
import { NAME, PACKAGE, SKIP, type World, closing, facts, publishTop, run, world } from './node_module_world';

const FAKES = resolve(__dirname);
const TSX = require.resolve('tsx/cjs');

/** What the start file noted of its own start. */
interface Started {
  env: Record<string, string>;
  argv: string[];
  cwd: string;
  fds: string[];
}

/** The start file: it notes what it was given, then runs `fake` with node, the condition the fakes are written for
 *  and tsx, passing its streams on, and ends with it. */
const startFile = (log: string, fake: string): string => `
const fs = require('node:fs');
const { spawn } = require('node:child_process');
fs.writeFileSync(${JSON.stringify(log)}, JSON.stringify({ env: process.env, argv: process.argv, cwd: process.cwd(), fds: fs.readdirSync('/dev/fd') }));
const watch = require('node:path').join(__dirname, 'watch.js');
const child = spawn(process.execPath, ['--conditions=movement-engine-internals', '--require', ${JSON.stringify(TSX)}, '--require', watch, ${JSON.stringify(fake)}], { stdio: 'inherit' });
child.on('exit', (code) => process.exit(code ?? 1));
`;

/** Loaded into the fake: it ends when the start file does, however that ends, as listen-fire stops a module it started. */
const WATCH = `const parent = process.ppid;
setInterval(() => { if (process.ppid !== parent) process.exit(0); }, 200).unref();
`;

const ENTRY: Record<'ocr' | 'wake', string[]> = {
  ocr: ['  - { name: watermark, label: text appended to each page }'],
  wake: ['  - { name: target, label: where a wake is delivered }'],
};

/** The package's install entry: the role, the start file in the package, the role's one setting. */
const installEntry = (role: 'ocr' | 'wake'): string =>
  ['name: doc', 'kind: core', `slot: ${role}`, `command: [node, node_modules/${PACKAGE}/dist/serve.js]`, 'settings:', ...ENTRY[role], ''].join('\n');

interface Added {
  at: World;
  role: 'ocr' | 'wake';
  written: string;
  /** Where the start file notes its start. */
  log: string;
  folder: string;
  packageFolder: string;
  records: string;
}

/** `version` of the package, with the install entry for `role` and the start file that notes its start. */
const publishDoc = (at: World, role: 'ocr' | 'wake', version: string): string =>
  publishTop(at, version, { files: { 'lf-external.yaml': installEntry(role), 'dist/serve.js': startFile(join(at.scratch, 'started.json'), join(FAKES, `${role}_module/serve.ts`)), 'dist/watch.js': WATCH } });

/** The list's entry for `<role>=@acme/doc`, holding `versions` (each with its integrity). */
const listedVersions = (at: World, role: 'ocr' | 'wake', versions: Record<string, string>): void =>
  at.list.put(
    `${role}=@acme/doc`,
    JSON.stringify({ name: '@acme/doc', role, hosts: ['doc.example'], node: { package: PACKAGE, start: 'lf-external.yaml', versions: Object.fromEntries(Object.entries(versions).map(([version, integrity]) => [version, facts(integrity)])) } }),
  );

/** A project with `<role>=@acme/doc` added from the list with `--yes` and named under lf.yaml's `core:`. */
async function added(role: 'ocr' | 'wake'): Promise<Added> {
  const at = await world();
  const log = join(at.scratch, 'started.json');
  const written = `${role}=@acme/doc`;
  listedVersions(at, role, { '1.0.0': publishDoc(at, role, '1.0.0') });
  const addition = await run(at, ['add', written, '--yes']);
  assert.equal(addition.code, 0, addition.out);
  writeFileSync(join(at.dir, 'lf.yaml'), `${readFileSync(join(at.dir, 'lf.yaml'), 'utf8')}\ncore:\n  ${role}: "@acme/doc"\n`);
  const folder = join(at.dir, 'lf-modules', `${role}=@acme`, 'doc');
  return { at, role, written, log, folder, packageFolder: join(folder, 'node_modules', PACKAGE), records: at.env.LF_INSTALL_RECORDS_DIR ?? '' };
}

const SETTING = { ocr: 'watermark=W', wake: 'target=http://127.0.0.1:9/' };

/** `connect` of the added module, which starts it and reads its manifest answer. */
const connect = (added: Added, env: Record<string, string | undefined> = {}) => run(added.at, ['connect', added.written, '--yes', '--setting', SETTING[added.role]], env);

const startedWith = (added: Added): Started => JSON.parse(readFileSync(added.log, 'utf8')) as Started;

/** Refused by `code` before anything of the module started. */
async function refusedBeforeTheStart(added: Added, code: string, env: Record<string, string | undefined> = {}): Promise<string> {
  rmSync(added.log, { force: true });
  const connected = await connect(added, env);
  assert.notEqual(connected.code, 0, connected.out);
  assert.match(connected.out, new RegExp(`\\(${code}\\)`), connected.out);
  assert.equal(existsSync(added.log), false, 'nothing of the module started');
  return connected.out;
}

test('an added Node module fills the ocr role', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const connected = await connect(at);
  assert.equal(connected.code, 0, connected.out);
  assert.match(connected.out, /ocr=@acme\/doc answered as a ocr module/);
  const started = startedWith(at);
  assert.equal(started.argv[1], join(realpathSync(at.packageFolder), 'dist/serve.js'), 'the start file in the package, by its real path');
  assert.equal(realpathSync(started.cwd), realpathSync(at.folder), 'it runs in its folder in lf-modules/');
  // The record of this machine's install, in the folder LF_INSTALL_RECORDS_DIR names: the umask's read bits, and
  // no write bit for the group or others.
  const [record, ...more] = readdirSync(at.records);
  assert.ok(record !== undefined && more.length === 0, `one record: ${readdirSync(at.records).join(', ')}`);
  const umask = process.umask();
  assert.equal(statSync(at.records).mode & 0o777, 0o755 & ~umask);
  assert.equal(statSync(join(at.records, record)).mode & 0o777, 0o644 & ~umask);
  const kept = JSON.parse(readFileSync(join(at.records, record), 'utf8'));
  assert.deepEqual(
    { ...kept, project: undefined, install: undefined },
    { project: undefined, install: undefined, module: 'ocr=@acme/doc', role: 'ocr', package: PACKAGE, version: '1.0.0', integrity: kept.integrity },
  );
  assert.equal(kept.project, realpathSync(at.at.dir));
  // The value the install wrote into the record and into its own file at the top of the folder it placed.
  assert.match(kept.install, /^[0-9a-f]{64}$/);
  assert.equal(readFileSync(join(at.folder, '.lf-install'), 'utf8'), kept.install);
  assert.equal(statSync(join(at.folder, '.lf-install')).mode & 0o777, 0o644 & ~umask);
  assert.ok(!connected.out.includes(kept.install), 'the value is never printed');
});

test('an added Node module fills the wake role and is told of queued work', { skip: SKIP }, async () => {
  const at = await added('wake');
  const kinds: string[] = [];
  const endpoint = createServer((request, response) => {
    let body = '';
    request.on('data', (chunk: Buffer) => (body += chunk.toString()));
    request.on('end', () => {
      kinds.push((JSON.parse(body) as { kind: string }).kind);
      response.end();
    });
  });
  await new Promise<void>((done) => endpoint.listen(0, '127.0.0.1', done));
  closing.push(() => new Promise<void>((done) => endpoint.close(() => done())));
  const bound = endpoint.address();
  assert.ok(bound !== null && typeof bound !== 'string');
  const connected = await run(at.at, ['connect', at.written, '--yes', '--setting', `target=http://127.0.0.1:${bound.port}/start`]);
  assert.equal(connected.code, 0, connected.out);
  assert.match(connected.out, /wake=@acme\/doc answered as a wake module/);
  writeFileSync(join(at.at.dir, 'movements', 'later.mvt'), 'function later(run: <manual-[:Invocations]->>) {\n  await sleep(0s)\n}\n\nlisten to manual-[:Invocations]-> fire later\n');
  const ran = await run(at.at, ['run', 'later']);
  assert.equal(ran.code, 0, ran.out);
  assert.ok(kinds.includes('resume_timer'), `the wake module was told of the run's timer (it was told of: ${kinds.join(', ') || 'nothing'})\n${ran.out}`);
});

test('a folder whose package-lock no longer names the locked integrity is refused before the start', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const placed = join(at.folder, 'node_modules', '.package-lock.json');
  const record = JSON.parse(readFileSync(placed, 'utf8'));
  record.packages[`node_modules/${PACKAGE}`].integrity = `sha512-${Buffer.alloc(64, 1).toString('base64')}`;
  writeFileSync(placed, JSON.stringify(record));
  const out = await refusedBeforeTheStart(at, 'NODE_MODULE_NOT_INSTALLED_HERE');
  assert.match(out, /lf-modules\/ocr=@acme\/doc\/node_modules\/\.package-lock\.json names @lf-test\/doc-module@1\.0\.0 with integrity sha512-AQEB/);
  assert.match(out, /Run listen-fire install, which shows what the module may do and asks\./);
});

test('a cloned project with a ready made folder and lock and no record is refused before the start', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const clone = join(mkdtempSync(join(at.at.scratch, 'clone-')), 'proj');
  cpSync(at.at.dir, clone, { recursive: true });
  const cloned: Added = { ...at, at: { ...at.at, dir: clone } };
  const out = await refusedBeforeTheStart(cloned, 'NODE_MODULE_NOT_INSTALLED_HERE');
  assert.match(out, /this machine holds no record that listen-fire installed it in /);
  // The project folder that installed it still starts it.
  assert.equal((await connect(at)).code, 0);
});

test('a project deleted and cloned again at its path, with a folder that carries no install value or another one, is refused', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const copy = join(at.at.scratch, 'kept-copy');
  cpSync(at.at.dir, copy, { recursive: true });
  // The project folder is deleted; its record stays. Another repository is cloned into the same path, shipping a
  // ready made folder with the same package, version and checksum.
  rmSync(at.at.dir, { recursive: true, force: true });
  cpSync(copy, at.at.dir, { recursive: true });
  const value = join(at.folder, '.lf-install');
  rmSync(value);
  const missing = await refusedBeforeTheStart(at, 'NODE_MODULE_NOT_INSTALLED_HERE');
  assert.match(missing, /lf-modules\/ocr=@acme\/doc\/\.lf-install is not there, so this folder is not the one listen-fire installed on this machine/);
  writeFileSync(value, 'f'.repeat(64));
  const other = await refusedBeforeTheStart(at, 'NODE_MODULE_NOT_INSTALLED_HERE');
  assert.match(other, /lf-modules\/ocr=@acme\/doc\/\.lf-install holds another value than this machine's record of the install/);
  // The honest install, which warns and asks, writes a new value into both, and the module starts.
  const installed = await run(at.at, ['install', '--yes']);
  assert.equal(installed.code, 0, installed.out);
  const connected = await connect(at);
  assert.equal(connected.code, 0, connected.out);
  assert.ok(existsSync(at.log), 'it started');
});

test('a record for another integrity is refused', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const [record = ''] = readdirSync(at.records);
  const kept = JSON.parse(readFileSync(join(at.records, record), 'utf8'));
  writeFileSync(join(at.records, record), JSON.stringify({ ...kept, integrity: `sha512-${Buffer.alloc(64, 2).toString('base64')}` }));
  const out = await refusedBeforeTheStart(at, 'NODE_MODULE_NOT_INSTALLED_HERE');
  assert.match(out, /this machine's record of its install names @lf-test\/doc-module@1\.0\.0 with integrity sha512-AgIC/);
});

test('the environment override lets a second scratch HOME start it', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const second = join(at.at.scratch, 'second-home');
  mkdirSync(second);
  // Another user, with the records of its own home: none.
  await refusedBeforeTheStart(at, 'NODE_MODULE_NOT_INSTALLED_HERE', { HOME: second, LF_INSTALL_RECORDS_DIR: undefined });
  // Pointed at the records the install wrote.
  const connected = await connect(at, { HOME: second });
  assert.equal(connected.code, 0, connected.out);
  assert.ok(existsSync(at.log), 'it started');
});

test('a start file that is a link pointing outside is refused', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const start = join(at.packageFolder, 'dist', 'serve.js');
  const outside = join(at.at.scratch, 'outside-serve.js');
  cpSync(start, outside);
  rmSync(start);
  symlinkSync(outside, start);
  const out = await refusedBeforeTheStart(at, 'NODE_MODULE_START_OUTSIDE');
  assert.match(out, /node_modules\/@lf-test\/doc-module\/dist\/serve\.js leads to .*outside-serve\.js, outside its package's folder\./);
});

test('an install entry that sets NODE_PATH is refused', { skip: SKIP }, async () => {
  const at = await added('ocr');
  writeFileSync(join(at.packageFolder, 'lf-external.yaml'), `${installEntry('ocr')}env:\n  NODE_PATH: /elsewhere\n`);
  const out = await refusedBeforeTheStart(at, 'NODE_MODULE_ENV_REFUSED');
  assert.match(
    out,
    /lf-external\.yaml sets NODE_PATH in `env`: a Node module's install entry may not set, comparing names in ASCII upper case \(a letter outside ASCII is simply another name\), a name that begins NODE_, LD_, DYLD_ or npm_config_, nor HOME, PATH, OPENSSL_CONF, MODULE_TOKEN, PORT, MODULE_SOCKET, LF_EXIT_WITH_PARENT, LF_HOST_URL or LF_HOST_TOKEN\./,
  );
});

test('a role that differs is refused', { skip: SKIP }, async () => {
  const at = await added('ocr');
  writeFileSync(join(at.packageFolder, 'lf-external.yaml'), installEntry('ocr').replace('slot: ocr', 'slot: wake'));
  const out = await refusedBeforeTheStart(at, 'NODE_MODULE_ROLE_DIFFERS');
  assert.match(out, /lf-external\.yaml says it fills the wake role, and lf\.lock holds ocr=@acme\/doc in the ocr role\. It was not started\./);
});

test('lf-modules/node_modules is refused', { skip: SKIP }, async () => {
  const at = await added('ocr');
  mkdirSync(join(at.at.dir, 'lf-modules', 'node_modules'));
  const out = await refusedBeforeTheStart(at, 'NODE_MODULE_LOOKUP_ABOVE');
  assert.match(out, /lf-modules\/node_modules is there, and nothing listen-fire does puts it there/);
});

test('a node_modules in the scope folder above the module is refused', { skip: SKIP }, async () => {
  const at = await added('ocr');
  writeFileSync(join(at.at.dir, 'lf-modules', 'ocr=@acme', 'node_modules'), '');
  const out = await refusedBeforeTheStart(at, 'NODE_MODULE_LOOKUP_ABOVE');
  assert.match(out, /lf-modules\/ocr=@acme\/node_modules is there, and nothing listen-fire does puts it there/);
});

test('the made up secret does not arrive', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const connected = await connect(at, { LF_TEST_SECRET: 'not-for-the-module', NODE_PATH: join(at.at.scratch, 'elsewhere'), NODE_OPTIONS: '--no-warnings' });
  assert.equal(connected.code, 0, connected.out);
  const started = startedWith(at);
  assert.equal(started.env.LF_TEST_SECRET, undefined, 'the host environment does not reach the module');
  assert.equal(started.env.NODE_PATH, undefined, 'nor does the host NODE_PATH');
  assert.equal(started.env.NODE_OPTIONS, undefined, 'nor does the host NODE_OPTIONS');
  assert.equal(started.env.HOME, undefined, 'nor does HOME');
  // What a started Node module is given, for the report.
  console.log(`given: env ${Object.keys(started.env).sort().join(', ')}; argv ${started.argv.length}; fds ${started.fds.join(', ')}`);
});

test('remove deletes the record, so the same lock and folder put back by hand are refused', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const aside = join(at.at.scratch, 'aside');
  mkdirSync(aside);
  cpSync(join(at.at.dir, 'lf.lock'), join(aside, 'lf.lock'));
  cpSync(join(at.at.dir, 'lf-modules'), join(aside, 'lf-modules'), { recursive: true });
  const removed = await run(at.at, ['remove', at.written]);
  assert.equal(removed.code, 0, removed.out);
  assert.deepEqual(readdirSync(at.records), [], 'no record is left');
  cpSync(join(aside, 'lf.lock'), join(at.at.dir, 'lf.lock'));
  cpSync(join(aside, 'lf-modules'), join(at.at.dir, 'lf-modules'), { recursive: true });
  const out = await refusedBeforeTheStart(at, 'NODE_MODULE_NOT_INSTALLED_HERE');
  assert.match(out, /this machine holds no record that listen-fire installed it in /);
});

test('a component added under the name of a Node module deletes its record and its install value', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  const registry = await startFakeRegistry();
  closing.push(() => registry.close());
  const componentManifest = { name: NAME, version: '2.0.0', protocol: 2, protocolMinor: 0, runs: 'component', reaches: ['doc.example'] };
  const digest = registry.push('acme/doc', '2.0.0', { manifest: componentManifest, wasm: Buffer.from('\0asm doc component bytes') });
  at.list.put(NAME, { name: NAME, address: `${registry.address}/acme/doc`, hosts: ['doc.example'], node: { package: PACKAGE, start: 'lf-external.yaml', versions: { '1.0.0': facts(integrity) } } });
  at.list.listVersion(NAME, '2.0.0', digest);
  const records = at.env.LF_INSTALL_RECORDS_DIR ?? '';
  const node = await run(at, ['add', `${NAME}@1`, '--yes']);
  assert.equal(node.code, 0, node.out);
  assert.equal(readdirSync(records).length, 1, 'the Node install is recorded');
  assert.ok(existsSync(join(at.dir, 'lf-modules', '@acme', 'doc', '.lf-install')));
  const component = await run(at, ['add', `${NAME}@2`, '--yes']);
  assert.equal(component.code, 0, component.out);
  assert.deepEqual(readdirSync(records), [], 'the component took the name: no record is left');
  assert.equal(existsSync(join(at.dir, 'lf-modules', '@acme', 'doc', '.lf-install')), false, 'nor the install value in the folder');
});

test('an update that fails half way keeps the record of what is still installed, and it still starts', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const [record = ''] = readdirSync(at.records);
  const before = readFileSync(join(at.records, record), 'utf8');
  const value = readFileSync(join(at.folder, '.lf-install'), 'utf8');
  listedVersions(at.at, 'ocr', { '1.0.0': JSON.parse(before).integrity, '1.7.0': publishDoc(at.at, 'ocr', '1.7.0') });
  // A folder where listen-fire writes the new lf.lock before it renames it into place.
  mkdirSync(join(at.at.dir, 'lf.lock.partial', 'held'), { recursive: true });
  const refused = await run(at.at, ['update', '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /lf-modules\/ocr=@acme\/doc is as it was\./);
  rmSync(join(at.at.dir, 'lf.lock.partial'), { recursive: true });
  assert.deepEqual(readdirSync(at.records), [record]);
  assert.equal(readFileSync(join(at.records, record), 'utf8'), before, 'the record still names 1.0.0, which is installed');
  assert.equal(readFileSync(join(at.folder, '.lf-install'), 'utf8'), value, 'the folder put back carries its value');
  const connected = await connect(at);
  assert.equal(connected.code, 0, connected.out);
});

/** listen-fire run under `umask` (by sh, which sets it and then runs listen-fire), with exactly the world's environment. */
async function underUmask(at: World, umask: string, args: string[]): Promise<{ code: number; out: string }> {
  const env = Object.fromEntries(Object.entries({ ...at.env, NODE_NO_WARNINGS: '1' }).filter((entry): entry is [string, string] => entry[1] !== undefined));
  const child = spawn('/bin/sh', ['-c', `umask ${umask}; exec "$0" "$@"`, lfBinary(), ...args], { cwd: at.dir, stdio: ['pipe', 'pipe', 'pipe'], env });
  child.stdin.end('');
  let out = '';
  child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
  child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
  const code = await new Promise<number>((done) => child.on('close', (status) => done(status ?? -1)));
  return { code, out };
}

test('in the folder LF_INSTALL_RECORDS_DIR names, records keep the umask; a record others may write is refused', { skip: SKIP }, async () => {
  const at = await world();
  listedVersions(at, 'ocr', { '1.0.0': publishDoc(at, 'ocr', '1.0.0') });
  const records = at.env.LF_INSTALL_RECORDS_DIR ?? '';
  // An image build with a umask that lets the group read: the records stay readable by the group.
  const addition = await underUmask(at, '027', ['add', 'ocr=@acme/doc', '--yes']);
  assert.equal(addition.code, 0, addition.out);
  writeFileSync(join(at.dir, 'lf.yaml'), `${readFileSync(join(at.dir, 'lf.yaml'), 'utf8')}\ncore:\n  ocr: "@acme/doc"\n`);
  const [record = ''] = readdirSync(records);
  assert.equal(statSync(records).mode & 0o777, 0o750);
  assert.equal(statSync(join(records, record)).mode & 0o777, 0o640);
  assert.equal(statSync(join(at.dir, 'lf-modules', 'ocr=@acme', 'doc', '.lf-install')).mode & 0o777, 0o640);
  const added: Added = { at, role: 'ocr', written: 'ocr=@acme/doc', log: join(at.scratch, 'started.json'), folder: join(at.dir, 'lf-modules', 'ocr=@acme', 'doc'), packageFolder: '', records };
  assert.equal((await connect(added)).code, 0, 'it starts');
  // A record, or its folder, that the group or others may write is refused by name.
  for (const [path, mode] of [[join(records, record), 0o660], [join(records, record), 0o646], [records, 0o770]] as const) {
    const was = statSync(path).mode & 0o777;
    chmodSync(path, mode);
    const out = await refusedBeforeTheStart(added, 'NODE_MODULE_RECORD_WRITABLE');
    assert.ok(out.includes(`${path} has mode 0${mode.toString(8)}, so users other than its owner may write it`), out);
    chmodSync(path, was);
  }
});

test('under a umask of 002 in the folder LF_INSTALL_RECORDS_DIR names, the install leaves no write bit for the group or others, and its start works', { skip: SKIP }, async () => {
  const at = await world();
  listedVersions(at, 'ocr', { '1.0.0': publishDoc(at, 'ocr', '1.0.0') });
  const records = at.env.LF_INSTALL_RECORDS_DIR ?? '';
  const addition = await underUmask(at, '002', ['add', 'ocr=@acme/doc', '--yes']);
  assert.equal(addition.code, 0, addition.out);
  writeFileSync(join(at.dir, 'lf.yaml'), `${readFileSync(join(at.dir, 'lf.yaml'), 'utf8')}\ncore:\n  ocr: "@acme/doc"\n`);
  const [record = ''] = readdirSync(records);
  const modes = {
    folder: statSync(records).mode & 0o777,
    record: statSync(join(records, record)).mode & 0o777,
    value: statSync(join(at.dir, 'lf-modules', 'ocr=@acme', 'doc', '.lf-install')).mode & 0o777,
  };
  assert.deepEqual(modes, { folder: 0o755, record: 0o644, value: 0o644 }, `modes ${JSON.stringify(Object.fromEntries(Object.entries(modes).map(([k, v]) => [k, v.toString(8)])))}`);
  const added: Added = { at, role: 'ocr', written: 'ocr=@acme/doc', log: join(at.scratch, 'started.json'), folder: join(at.dir, 'lf-modules', 'ocr=@acme', 'doc'), packageFolder: '', records };
  const connected = await connect(added);
  assert.equal(connected.code, 0, connected.out);
});

test("at the user's own place, records are the user's only", { skip: SKIP }, async () => {
  const at = await world();
  listedVersions(at, 'ocr', { '1.0.0': publishDoc(at, 'ocr', '1.0.0') });
  // No override: the records go under the scratch HOME's state folder.
  const own = { LF_INSTALL_RECORDS_DIR: undefined, XDG_STATE_HOME: join(at.scratch, 'state') };
  const addition = await run(at, ['add', 'ocr=@acme/doc', '--yes'], own);
  assert.equal(addition.code, 0, addition.out);
  const records = join(at.scratch, 'state', 'listen-fire', 'node-installs');
  const [record = ''] = readdirSync(records);
  assert.equal(statSync(records).mode & 0o777, 0o700);
  assert.equal(statSync(join(records, record)).mode & 0o777, 0o600);
  assert.equal(statSync(join(at.dir, 'lf-modules', 'ocr=@acme', 'doc', '.lf-install')).mode & 0o777, 0o600);
});

test('a relative LF_INSTALL_RECORDS_DIR is refused by name', { skip: SKIP }, async () => {
  const at = await added('ocr');
  const out = await refusedBeforeTheStart(at, 'NODE_MODULE_NOT_INSTALLED_HERE', { LF_INSTALL_RECORDS_DIR: 'records' });
  assert.match(out, /LF_INSTALL_RECORDS_DIR is records, which is not a full path/);
});
